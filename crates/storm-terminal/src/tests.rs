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

#[test]
fn scrollback_selection_and_exit_remain_available() {
    let temp = tempfile::tempdir().unwrap();
    let session = Session::start(temp.path(), Path::new("/bin/sh")).unwrap();
    session
        .write(
            b"stty -echo; printf '\\033[2J\\033[H'; printf 'alpha "
                .iter()
                .copied()
                .chain("猫 é".as_bytes().iter().copied())
                .chain(b" omega\\n'; exit 7\n".iter().copied())
                .collect(),
        )
        .unwrap();
    wait_for(&session, |s| {
        s.exited && s.text().contains("alpha 猫 é omega")
    });
    let screen = session.snapshot();
    assert_eq!(screen.exit_status.as_deref(), Some("Exit code 7"));
    let cell = screen.cells.iter().find(|c| c.text == "猫").unwrap();
    assert_eq!(cell.width, 2);
    session
        .select(cell.row, cell.column, false, Some(SelectionType::Simple))
        .unwrap();
    session
        .select(cell.row, cell.column + 4, true, None)
        .unwrap();
    let copied = session
        .copy_selection()
        .unwrap()
        .recv_blocking()
        .unwrap()
        .unwrap();
    assert_eq!(copied, "猫 é ");
    assert!(session.write(b"ignored".to_vec()).is_err());
}

#[test]
fn heavy_output_is_bounded_and_snapshots_do_not_wait_for_parsing() {
    let temp = tempfile::tempdir().unwrap();
    let session = Session::start(temp.path(), Path::new("/bin/sh")).unwrap();
    session
        .write(b"stty -echo; seq 1 20000; printf 'LOAD_DONE\\n'; exit\n".to_vec())
        .unwrap();
    let start = std::time::Instant::now();
    for _ in 0..10000 {
        std::hint::black_box(session.snapshot());
    }
    assert!(start.elapsed() < Duration::from_secs(2));
    wait_for(&session, |s| s.exited && s.text().contains("LOAD_DONE"));
    assert_eq!(session.snapshot().history, SCROLLBACK_LINES);
    session.scroll_top();
    wait_for(&session, |s| s.display_offset == SCROLLBACK_LINES);
    assert!(!session.snapshot().text().contains("LOAD_DONE"));
    session.scroll_bottom();
    wait_for(&session, |s| {
        s.display_offset == 0 && s.text().contains("LOAD_DONE")
    });
}

#[test]
fn zsh_runs_vim_with_unicode_resize_and_alternate_screen() {
    let temp = tempfile::tempdir().unwrap();
    let session = Session::start(temp.path(), Path::new("/bin/zsh")).unwrap();
    session
        .write(b"/usr/bin/vim -Nu NONE -n terminal.txt\r".to_vec())
        .unwrap();
    wait_for(&session, |s| {
        s.alternate && s.text().contains("terminal.txt")
    });
    session.resize(72, 20).unwrap();
    wait_for(&session, |s| s.columns == 72 && s.rows == 20 && s.alternate);
    session
        .write(
            ":set encoding=utf-8\riПривет 猫 é\x1b:wq\r"
                .as_bytes()
                .to_vec(),
        )
        .unwrap();
    wait_for(&session, |s| !s.alternate);
    assert_eq!(
        std::fs::read_to_string(temp.path().join("terminal.txt")).unwrap(),
        "Привет 猫 é\n"
    );
    session.write(b"exit\r".to_vec()).unwrap();
    wait_for(&session, |s| s.exited);
}

#[test]
fn sessions_are_independent_and_closing_stops_foreground_job() {
    let temp = tempfile::tempdir().unwrap();
    let first = Session::start(temp.path(), Path::new("/bin/zsh")).unwrap();
    let second = Session::start(temp.path(), Path::new("/bin/sh")).unwrap();
    first
        .write(b"sh -c 'echo $$ > child.pid; exec sleep 30'\r".to_vec())
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let pid_path = temp.path().join("child.pid");
    while !pid_path.exists() && std::time::Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    let pid: i32 = std::fs::read_to_string(pid_path)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    second
        .write(b"printf 'SECOND_ALIVE\\n'\n".to_vec())
        .unwrap();
    wait_for(&second, |s| s.text().contains("\nSECOND_ALIVE"));
    drop(first);
    let pid = nix::unistd::Pid::from_raw(pid);
    while nix::sys::signal::kill(pid, None).is_ok() && std::time::Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        nix::sys::signal::kill(pid, None).is_err(),
        "foreground job survived closing its terminal"
    );
    second.write(b"printf 'STILL_ALIVE\\n'\n".to_vec()).unwrap();
    wait_for(&second, |s| s.text().contains("\nSTILL_ALIVE"));
}

#[test]
#[ignore = "requires STORM_LAZYGIT pointing to a local lazygit binary"]
fn lazygit_uses_alternate_screen_and_returns_to_shell() {
    let executable = std::env::var("STORM_LAZYGIT").expect("STORM_LAZYGIT is required");
    let temp = tempfile::tempdir().unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(temp.path())
            .status()
            .unwrap()
            .success()
    );
    let session = Session::start(temp.path(), Path::new("/bin/zsh")).unwrap();
    let quoted = executable.replace('\'', "'\\''");
    session
        .write(format!("XDG_CONFIG_HOME='{}' '{}'\r", temp.path().display(), quoted).into_bytes())
        .unwrap();
    wait_for(&session, |s| {
        s.alternate && s.text().to_lowercase().contains("lazygit")
    });
    session.resize(110, 30).unwrap();
    wait_for(&session, |s| s.columns == 110 && s.rows == 30);
    // First launch shows a welcome popup that requires Enter.
    session.write(b"\r".to_vec()).unwrap();
    wait_for(&session, |s| !s.text().contains("Thanks for using lazygit"));
    session.write(b"q".to_vec()).unwrap();
    wait_for(&session, |s| !s.alternate);
}
