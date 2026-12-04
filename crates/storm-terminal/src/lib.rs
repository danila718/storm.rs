//! PTY sessions and terminal protocols; no window-system dependency.
pub mod input;
mod screen;
pub use alacritty_terminal::{selection::SelectionType, vte::ansi::CursorShape};
pub use screen::{Cell, Screen};

use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point, Side},
    selection::Selection,
    term::{Config, Osc52},
    vte::ansi::{Processor, Rgb},
};
use anyhow::{Context, Result, bail};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::{
    io::{Read, Write},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

pub const SCROLLBACK_LINES: usize = 5000;
pub const MAX_INPUT_BYTES: usize = 1024 * 1024;
#[derive(Clone, Copy)]
struct Size {
    columns: usize,
    rows: usize,
}
impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.columns
    }
}
#[derive(Default)]
struct Metadata {
    title: String,
    exit_status: Option<String>,
    error: Option<String>,
}
enum Command {
    Resize(Size),
    Scroll(Scroll),
    Select {
        row: usize,
        column: usize,
        right: bool,
        kind: Option<SelectionType>,
    },
    ClearSelection,
    Copy(async_channel::Sender<Option<String>>),
}
struct Listener {
    input: mpsc::SyncSender<Vec<u8>>,
    metadata: Arc<Mutex<Metadata>>,
    size: Arc<Mutex<Size>>,
}
impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let reply = match event {
            Event::PtyWrite(text) => Some(text),
            Event::Title(title) => {
                self.metadata.lock().unwrap().title = title
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(128)
                    .collect();
                None
            }
            Event::ResetTitle => {
                self.metadata.lock().unwrap().title.clear();
                None
            }
            Event::ColorRequest(index, reply) => {
                let rgb = screen::color_index(index);
                Some(reply(Rgb {
                    r: (rgb >> 16) as u8,
                    g: (rgb >> 8) as u8,
                    b: rgb as u8,
                }))
            }
            Event::TextAreaSizeRequest(reply) => {
                let size = self.size.lock().unwrap();
                Some(reply(WindowSize {
                    num_lines: size.rows as u16,
                    num_cols: size.columns as u16,
                    cell_width: 8,
                    cell_height: 18,
                }))
            }
            _ => None,
        };
        if let Some(reply) = reply {
            let _ = self.input.try_send(reply.into_bytes());
        }
    }
}

/// The UI only clones an immutable published screen, never locks the emulator.
pub struct Session {
    screen: Arc<Mutex<Arc<Screen>>>,
    commands: mpsc::SyncSender<Command>,
    input: mpsc::SyncSender<Vec<u8>>,
    stop: Arc<AtomicBool>,
    exited: Arc<AtomicBool>,
    updates: async_channel::Receiver<()>,
}
impl Session {
    pub fn start(root: &Path, shell: &Path) -> Result<Self> {
        let size = Size {
            columns: 100,
            rows: 24,
        };
        let pair = native_pty_system()
            .openpty(pty_size(size))
            .context("Open PTY")?;
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let mut command = CommandBuilder::new(shell);
        command.cwd(root);
        command.env("PATH", storm_platform::tool_path());
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        let mut child = pair.slave.spawn_command(command).context("Start shell")?;
        drop(pair.slave);
        let (commands, receiver) = mpsc::sync_channel(256);
        // Bounded independently: a blocked PTY write cannot block resize or selection.
        let (input, input_rx) = mpsc::sync_channel::<Vec<u8>>(16);
        let (updates_tx, updates) = async_channel::bounded(1);
        let metadata = Arc::new(Mutex::new(Metadata::default()));
        let shared_size = Arc::new(Mutex::new(size));
        let terminal = Arc::new(Mutex::new(Term::new(
            Config {
                scrolling_history: SCROLLBACK_LINES,
                osc52: Osc52::Disabled,
                ..Config::default()
            },
            &size,
            Listener {
                input: input.clone(),
                metadata: metadata.clone(),
                size: shared_size.clone(),
            },
        )));
        let screen = Arc::new(Mutex::new(Arc::new(screen::snapshot(
            &*terminal.lock().unwrap(),
        ))));
        let stop = Arc::new(AtomicBool::new(false));
        let exited = Arc::new(AtomicBool::new(false));
        let dirty = Arc::new(AtomicBool::new(true));

        let read_terminal = terminal.clone();
        let read_dirty = dirty.clone();
        let read_metadata = metadata.clone();
        let read_stop = stop.clone();
        thread::spawn(move || {
            let mut parser: Processor = Processor::new();
            let mut bytes = [0; 8192];
            while !read_stop.load(Ordering::Acquire) {
                match reader.read(&mut bytes) {
                    Ok(0) => break,
                    Ok(count) => {
                        parser.advance(&mut *read_terminal.lock().unwrap(), &bytes[..count]);
                        read_dirty.store(true, Ordering::Release);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(error) => {
                        // Unix PTYs commonly report EIO after the slave closes.
                        if error.raw_os_error() != Some(5) {
                            read_metadata.lock().unwrap().error =
                                Some(format!("PTY read: {error}"));
                            read_dirty.store(true, Ordering::Release);
                        }
                        break;
                    }
                }
            }
        });
        let supervisor_stop = stop.clone();
        let supervisor_exited = exited.clone();
        let supervisor_dirty = dirty.clone();
        let supervisor_metadata = metadata.clone();
        thread::spawn(move || {
            let status = loop {
                match child.try_wait() {
                    Ok(Some(status)) => break Ok(status),
                    Err(error) => break Err(error),
                    _ => {}
                }
                if supervisor_stop.load(Ordering::Acquire) {
                    let _ = child.kill();
                    break child.wait();
                }
                thread::sleep(Duration::from_millis(25));
            };
            supervisor_metadata.lock().unwrap().exit_status = Some(match status {
                Ok(status) => status.signal().map_or_else(
                    || format!("Exit code {}", status.exit_code()),
                    |signal| format!("Signal: {signal}"),
                ),
                Err(error) => format!("Wait failed: {error}"),
            });
            supervisor_exited.store(true, Ordering::Release);
            supervisor_dirty.store(true, Ordering::Release);
        });
        let writer_stop = stop.clone();
        let writer_exited = exited.clone();
        let writer_dirty = dirty.clone();
        let writer_metadata = metadata.clone();
        thread::spawn(move || {
            while !writer_stop.load(Ordering::Acquire) && !writer_exited.load(Ordering::Acquire) {
                match input_rx.recv_timeout(Duration::from_millis(25)) {
                    Ok(bytes) => {
                        if let Err(error) = writer.write_all(&bytes).and_then(|_| writer.flush()) {
                            writer_metadata.lock().unwrap().error =
                                Some(format!("PTY write: {error}"));
                            writer_dirty.store(true, Ordering::Release);
                            break;
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        let worker_terminal = terminal.clone();
        let worker_stop = stop.clone();
        let worker_dirty = dirty.clone();
        let worker_metadata = metadata.clone();
        thread::spawn(move || {
            // Keep selection, scrolling and resizing available after process exit.
            while !worker_stop.load(Ordering::Acquire) {
                let command = match receiver.recv_timeout(Duration::from_millis(25)) {
                    Ok(command) => command,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                match command {
                    Command::Resize(size) => {
                        worker_terminal.lock().unwrap().resize(size);
                        *shared_size.lock().unwrap() = size;
                        if let Err(error) = pair.master.resize(pty_size(size)) {
                            worker_metadata.lock().unwrap().error =
                                Some(format!("PTY resize: {error}"));
                        }
                    }
                    Command::Scroll(scroll) => {
                        worker_terminal.lock().unwrap().scroll_display(scroll)
                    }
                    Command::ClearSelection => worker_terminal.lock().unwrap().selection = None,
                    Command::Select {
                        row,
                        column,
                        right,
                        kind,
                    } => {
                        let mut term = worker_terminal.lock().unwrap();
                        let point = Point::new(
                            Line(
                                row.min(term.screen_lines() - 1) as i32
                                    - term.grid().display_offset() as i32,
                            ),
                            Column(column.min(term.columns() - 1)),
                        );
                        let side = if right { Side::Right } else { Side::Left };
                        if let Some(kind) = kind {
                            term.selection = Some(Selection::new(kind, point, side));
                        } else if let Some(selection) = &mut term.selection {
                            selection.update(point, side);
                        }
                    }
                    Command::Copy(reply) => {
                        let _ =
                            reply.try_send(worker_terminal.lock().unwrap().selection_to_string());
                    }
                }
                worker_dirty.store(true, Ordering::Release);
            }
            // PTY reader/writer clones also own the master fd. Stop foreground jobs
            // explicitly before dropping it, including a writer blocked by a TUI.
            #[cfg(unix)]
            if let Some(pid) = pair.master.process_group_leader().filter(|pid| *pid > 0) {
                let _ = nix::sys::signal::killpg(
                    nix::unistd::Pid::from_raw(pid),
                    nix::sys::signal::Signal::SIGHUP,
                );
                let _ = nix::sys::signal::killpg(
                    nix::unistd::Pid::from_raw(pid),
                    nix::sys::signal::Signal::SIGKILL,
                );
            }
        });
        let publish_stop = stop.clone();
        let publish_exited = exited.clone();
        let published = screen.clone();
        thread::spawn(move || {
            while !publish_stop.load(Ordering::Acquire) {
                if dirty.swap(false, Ordering::AcqRel) {
                    let mut snapshot = screen::snapshot(&*terminal.lock().unwrap());
                    let metadata = metadata.lock().unwrap();
                    snapshot.title = metadata.title.clone();
                    snapshot.exit_status = metadata.exit_status.clone();
                    snapshot.error = metadata.error.clone();
                    snapshot.exited = publish_exited.load(Ordering::Acquire);
                    *published.lock().unwrap() = Arc::new(snapshot);
                    let _ = updates_tx.try_send(());
                }
                thread::sleep(Duration::from_millis(16));
            }
        });
        Ok(Self {
            screen,
            commands,
            input,
            stop,
            exited,
            updates,
        })
    }
    pub fn updates(&self) -> async_channel::Receiver<()> {
        self.updates.clone()
    }
    pub fn write(&self, bytes: Vec<u8>) -> Result<()> {
        self.write_protocol(bytes)?;
        self.scroll_bottom();
        Ok(())
    }
    pub fn write_protocol(&self, bytes: Vec<u8>) -> Result<()> {
        if bytes.len() > MAX_INPUT_BYTES {
            bail!("Terminal input is limited to 1 MiB per paste");
        }
        if self.exited.load(Ordering::Acquire) {
            bail!("Shell has exited; start a new session or restart this one");
        }
        self.input
            .try_send(bytes)
            .context("Terminal input queue is full or closed")?;
        Ok(())
    }
    pub fn resize(&self, columns: usize, rows: usize) -> Result<()> {
        self.command(Command::Resize(Size {
            columns: columns.clamp(2, 500),
            rows: rows.clamp(1, 200),
        }))
    }
    pub fn scroll(&self, lines: i32) {
        let _ = self.command(Command::Scroll(Scroll::Delta(lines)));
    }
    pub fn scroll_bottom(&self) {
        let _ = self.command(Command::Scroll(Scroll::Bottom));
    }
    pub fn scroll_top(&self) {
        let _ = self.command(Command::Scroll(Scroll::Top));
    }
    pub fn clear_selection(&self) {
        let _ = self.command(Command::ClearSelection);
    }
    pub fn select(
        &self,
        row: usize,
        column: usize,
        right: bool,
        kind: Option<SelectionType>,
    ) -> Result<()> {
        self.command(Command::Select {
            row,
            column,
            right,
            kind,
        })
    }
    pub fn copy_selection(&self) -> Result<async_channel::Receiver<Option<String>>> {
        let (tx, rx) = async_channel::bounded(1);
        self.command(Command::Copy(tx))?;
        Ok(rx)
    }
    fn command(&self, command: Command) -> Result<()> {
        self.commands
            .try_send(command)
            .context("Terminal control queue is full or closed")
    }
    pub fn snapshot(&self) -> Arc<Screen> {
        self.screen.lock().unwrap().clone()
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
fn pty_size(size: Size) -> PtySize {
    PtySize {
        rows: size.rows as u16,
        cols: size.columns as u16,
        pixel_width: (size.columns * 8) as u16,
        pixel_height: (size.rows * 18) as u16,
    }
}
#[cfg(test)]
mod tests;
