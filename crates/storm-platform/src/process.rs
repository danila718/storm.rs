//! Bounded subprocess capture. Call only on a background worker.
use anyhow::{Context, Result, bail};
use std::{
    ffi::OsStr,
    io::{Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub struct Output {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}
pub fn capture(program: &OsStr, args: &[&OsStr], cwd: &Path) -> Result<Output> {
    capture_with_input(program, args, cwd, None, Duration::from_secs(15))
}
pub fn capture_with_input(
    program: &OsStr,
    args: &[&OsStr],
    cwd: &Path,
    input: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<Output> {
    let mut command = Command::new(program);
    crate::configure_tool(&mut command);
    command
        .args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_PAGER", "cat")
        .env("GIT_EDITOR", "true")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child =
        Guard(Some(command.spawn().with_context(|| {
            format!("Cannot start {}", program.to_string_lossy())
        })?));
    let process = child.0.as_mut().unwrap();
    let stdout = process.stdout.take().context("Missing stdout")?;
    let stderr = process.stderr.take().context("Missing stderr")?;
    let (out_tx, out_rx) = mpsc::channel();
    let (err_tx, err_rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = out_tx.send(bounded_read(stdout));
    });
    thread::spawn(move || {
        let _ = err_tx.send(bounded_read(stderr));
    });
    let writer = input.map(|bytes| {
        let mut stdin = process.stdin.take().unwrap();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(stdin.write_all(&bytes));
        });
        rx
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = process.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            bail!(
                "Tool timed out after {} seconds; refresh its state before retrying",
                timeout.as_secs()
            );
        }
        thread::sleep(Duration::from_millis(10));
    };
    let remaining = || deadline.saturating_duration_since(Instant::now());
    let stdout = out_rx
        .recv_timeout(remaining())
        .context("Timed out waiting for tool stdout")??;
    let stderr = err_rx
        .recv_timeout(remaining())
        .context("Timed out waiting for tool stderr")??;
    if let Some(writer) = writer {
        let result = writer
            .recv_timeout(remaining())
            .context("Timed out writing tool input")?;
        if status.success() {
            result.context("Cannot write tool input")?;
        }
    }
    child.0 = None;
    Ok(Output {
        code: status.code(),
        stdout,
        stderr,
    })
}
struct Guard(Option<Child>);
impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(child) = self.0.as_mut() {
            terminate_group(child);
            let _ = child.wait();
        }
    }
}
/// Only for children spawned in their own process group. Does not wait on pipes.
pub fn terminate_group(child: &mut Child) {
    #[cfg(unix)]
    {
        use nix::{
            sys::signal::{Signal, killpg},
            unistd::Pid,
        };
        let _ = killpg(Pid::from_raw(child.id() as i32), Signal::SIGKILL);
    }
    let _ = child.kill();
}
fn bounded_read(mut reader: impl Read) -> Result<Vec<u8>> {
    const LIMIT: usize = 8 * 1024 * 1024;
    let mut result = Vec::new();
    let mut buffer = [0; 8192];
    let mut overflow = false;
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        if result.len() + count <= LIMIT {
            result.extend_from_slice(&buffer[..count]);
        } else {
            overflow = true;
        }
    }
    if overflow {
        bail!("Tool output exceeded 8 MiB");
    }
    Ok(result)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn capture_bounds_stdin_and_descendant_pipe_lifetime() {
        for (script, input) in [
            ("sleep 5", Some(vec![b'x'; 1024 * 1024])),
            ("sleep 5 & exit 0", None),
        ] {
            let start = Instant::now();
            let result = capture_with_input(
                "sh".as_ref(),
                &["-c".as_ref(), script.as_ref()],
                Path::new("/tmp"),
                input,
                Duration::from_millis(150),
            );
            assert!(result.is_err());
            assert!(start.elapsed() < Duration::from_secs(2));
        }
    }
}
