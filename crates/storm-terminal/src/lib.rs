//! One PTY and terminal emulator, with no dependency on GPUI.
use alacritty_terminal::{
    Term,
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    term::{Config, Osc52, TermMode, cell::Flags},
    vte::ansi::{Color, NamedColor, Processor},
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
enum Command {
    Write(Vec<u8>),
    Resize(Size),
    Scroll(i32),
}
struct Listener(mpsc::SyncSender<Command>);
impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            let _ = self.0.try_send(Command::Write(text.into_bytes()));
        }
    }
}
#[derive(Clone, Debug)]
pub struct Cell {
    pub row: usize,
    pub column: usize,
    pub text: String,
    pub foreground: u32,
    pub background: u32,
    pub bold: bool,
}
#[derive(Clone, Debug, Default)]
pub struct Screen {
    pub cells: Vec<Cell>,
    pub cursor: Option<(usize, usize)>,
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    pub exited: bool,
}
impl Screen {
    pub fn text(&self) -> String {
        let mut text = String::new();
        let mut row = 0;
        for cell in &self.cells {
            while row < cell.row {
                text.push('\n');
                row += 1;
            }
            text.push_str(&cell.text);
        }
        text
    }
}
pub struct Session {
    terminal: Arc<Mutex<Term<Listener>>>,
    commands: mpsc::SyncSender<Command>,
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
        command.env("TERM", "xterm-256color");
        let mut child = pair.slave.spawn_command(command).context("Start shell")?;
        drop(pair.slave);
        let (commands, receiver) = mpsc::sync_channel(64);
        let (updates_tx, updates) = async_channel::bounded(1);
        let terminal = Arc::new(Mutex::new(Term::new(
            Config {
                scrolling_history: 2000,
                osc52: Osc52::Disabled,
                ..Config::default()
            },
            &size,
            Listener(commands.clone()),
        )));
        let stop = Arc::new(AtomicBool::new(false));
        let exited = Arc::new(AtomicBool::new(false));
        let read_terminal = terminal.clone();
        let read_updates = updates_tx.clone();
        let read_exited = exited.clone();
        thread::spawn(move || {
            let mut parser: Processor = Processor::new();
            let mut bytes = [0; 8192];
            loop {
                match reader.read(&mut bytes) {
                    Ok(0) => break,
                    Ok(count) => {
                        parser.advance(&mut *read_terminal.lock().unwrap(), &bytes[..count]);
                        let _ = read_updates.try_send(());
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            read_exited.store(true, Ordering::Release);
            let _ = read_updates.try_send(());
        });
        let supervisor_stop = stop.clone();
        let supervisor_exited = exited.clone();
        let supervisor_updates = updates_tx.clone();
        thread::spawn(move || {
            while !supervisor_stop.load(Ordering::Acquire) {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
            supervisor_exited.store(true, Ordering::Release);
            let _ = supervisor_updates.try_send(());
        });
        let worker_terminal = terminal.clone();
        let worker_stop = stop.clone();
        let worker_exited = exited.clone();
        thread::spawn(move || {
            while !worker_stop.load(Ordering::Acquire) && !worker_exited.load(Ordering::Acquire) {
                match receiver.recv_timeout(Duration::from_millis(50)) {
                    Ok(Command::Write(bytes)) => {
                        worker_terminal
                            .lock()
                            .unwrap()
                            .scroll_display(Scroll::Bottom);
                        if writer
                            .write_all(&bytes)
                            .and_then(|_| writer.flush())
                            .is_err()
                        {
                            break;
                        }
                    }
                    Ok(Command::Resize(size)) => {
                        // Both emulator and PTY resize on the worker, never on the UI thread.
                        worker_terminal.lock().unwrap().resize(size);
                        if let Err(error) = pair.master.resize(pty_size(size)) {
                            tracing::warn!(%error, "PTY resize failed");
                        }
                        let _ = updates_tx.try_send(());
                    }
                    Ok(Command::Scroll(lines)) => {
                        worker_terminal
                            .lock()
                            .unwrap()
                            .scroll_display(Scroll::Delta(lines));
                        let _ = updates_tx.try_send(());
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            worker_stop.store(true, Ordering::Release);
            drop(writer);
            drop(pair.master);
            worker_exited.store(true, Ordering::Release);
            let _ = updates_tx.try_send(());
        });
        Ok(Self {
            terminal,
            commands,
            stop,
            exited,
            updates,
        })
    }
    pub fn updates(&self) -> async_channel::Receiver<()> {
        self.updates.clone()
    }
    pub fn write(&self, bytes: Vec<u8>) -> Result<()> {
        if bytes.len() > 65536 {
            bail!("Paste is limited to 64 KiB in the prototype");
        }
        self.commands
            .try_send(Command::Write(bytes))
            .context("Terminal input queue is full or closed")
    }
    pub fn resize(&self, columns: usize, rows: usize) -> Result<()> {
        self.commands
            .try_send(Command::Resize(Size {
                columns: columns.clamp(2, 500),
                rows: rows.clamp(1, 200),
            }))
            .context("Terminal resize queue is full or closed")
    }
    pub fn scroll(&self, lines: i32) {
        let _ = self.commands.try_send(Command::Scroll(lines));
    }
    pub fn snapshot(&self) -> Screen {
        let term = self.terminal.lock().unwrap();
        let content = term.renderable_content();
        let cursor = if content.mode.contains(TermMode::SHOW_CURSOR) && content.display_offset == 0
        {
            Some((
                content.cursor.point.line.0.max(0) as usize,
                content.cursor.point.column.0,
            ))
        } else {
            None
        };
        let cells = content
            .display_iter
            .filter_map(|cell| {
                let row = cell.point.line.0 + content.display_offset as i32;
                if row < 0 || cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    return None;
                }
                let mut text = cell.c.to_string();
                if let Some(extra) = cell.zerowidth() {
                    text.extend(extra);
                }
                let mut foreground = color(cell.fg);
                let mut background = color(cell.bg);
                if cell.flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut foreground, &mut background);
                }
                if cell.flags.contains(Flags::HIDDEN) {
                    foreground = background;
                }
                Some(Cell {
                    row: row as usize,
                    column: cell.point.column.0,
                    text,
                    foreground,
                    background,
                    bold: cell.flags.contains(Flags::BOLD),
                })
            })
            .collect();
        Screen {
            cells,
            cursor,
            app_cursor: content.mode.contains(TermMode::APP_CURSOR),
            bracketed_paste: content.mode.contains(TermMode::BRACKETED_PASTE),
            exited: self.exited.load(Ordering::Acquire),
        }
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
        pixel_width: 0,
        pixel_height: 0,
    }
}
fn color(value: Color) -> u32 {
    const PALETTE: [u32; 16] = [
        0x20232b, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xd7dae0, 0x676e7b,
        0xff7a85, 0xb5e890, 0xffd68a, 0x85c7ff, 0xdf9aff, 0x80e0ef, 0xffffff,
    ];
    let index = match value {
        Color::Spec(rgb) => {
            return u32::from(rgb.r) << 16 | u32::from(rgb.g) << 8 | u32::from(rgb.b);
        }
        Color::Named(NamedColor::Background) => return 0x171a21,
        Color::Named(name) => name as usize,
        Color::Indexed(index) => usize::from(index),
    };
    if index < 16 {
        return PALETTE[index];
    }
    if index < 232 {
        let i = index - 16;
        let channel = |x: usize| if x == 0 { 0 } else { 55 + x * 40 };
        return ((channel(i / 36) << 16) | (channel(i / 6 % 6) << 8) | channel(i % 6)) as u32;
    }
    if index < 256 {
        return ((8 + (index - 232) * 10) * 0x010101) as u32;
    }
    0xd7dae0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_pty_resizes_accepts_input_and_interrupts_foreground_job() {
        let temp = tempfile::tempdir().unwrap();
        let session = Session::start(temp.path(), Path::new("/bin/sh")).unwrap();
        session.resize(92, 17).unwrap();
        session
            .write(b"printf '\\033[31mCOLOR\\033[0m'; printf '\\n'; stty size; pwd\n".to_vec())
            .unwrap();
        wait_for(&session, |s| {
            s.text().contains("17 92") && s.text().contains(&temp.path().display().to_string())
        });
        assert!(
            session
                .snapshot()
                .cells
                .iter()
                .any(|c| c.text == "C" && c.foreground == 0xe06c75)
        );
        session.write(b"sleep 30\n".to_vec()).unwrap();
        thread::sleep(Duration::from_millis(150));
        session.write(vec![3]).unwrap();
        session
            .write(b"printf 'INTERRUPTED_OK\\n'\n".to_vec())
            .unwrap();
        wait_for(&session, |s| s.text().contains("\nINTERRUPTED_OK"));
        session.write(b"exit\n".to_vec()).unwrap();
        wait_for(&session, |s| s.exited);
    }
    fn wait_for(session: &Session, predicate: impl Fn(&Screen) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if predicate(&session.snapshot()) {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("PTY expectation failed: {}", session.snapshot().text());
    }
}
