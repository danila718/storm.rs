use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    path::PathBuf,
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};
use storm_core::{DocumentId, DocumentSnapshot, DocumentVersion};
use storm_lsp::{Client, Hub};
fn client(root: &std::path::Path) -> Result<Client> {
    let mut command = Command::new("python3");
    command.arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_server.py"));
    Client::spawn(root, command, json!({}))
}
#[test]
fn multiple_documents_cancel_stale_responses_and_isolate_stopped_server() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let first = client(&root)?;
    let second = client(&root)?;
    let a = DocumentSnapshot {
        id: DocumentId(1),
        version: DocumentVersion(1),
        path: root.join("a.php"),
        text: Arc::from("<?php // 😀"),
    };
    let b = DocumentSnapshot {
        id: DocumentId(2),
        path: root.join("b.php"),
        ..a.clone()
    };
    first.sync(&a)?;
    first.sync(&b)?;
    let state = first.request("test/state", json!({}))?;
    assert_eq!(state["opened"].as_object().unwrap().len(), 2);
    let pending = first.clone();
    let doc = a.clone();
    let request = std::thread::spawn(move || {
        pending.document_request(
            &doc,
            "textDocument/hover",
            json!({"position":{"line":0,"character":2}}),
        )
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    while !root.join("waiting").exists() {
        ensure!(Instant::now() < deadline, "Mock did not receive request");
        std::thread::sleep(Duration::from_millis(5));
    }
    let updated = DocumentSnapshot {
        version: DocumentVersion(2),
        text: Arc::from("<?php // changed 😀"),
        ..a.clone()
    };
    first.invalidate(&updated.path, updated.id, updated.version);
    assert!(request.join().unwrap().is_err());
    first.sync(&updated)?;
    let state = first.request("test/state", json!({}))?;
    assert_eq!(state["cancelled"].as_array().unwrap().len(), 1);
    let diagnostics = first.diagnostics();
    assert_eq!(diagnostics[&storm_lsp::file_uri(&a.path)?]["version"], 2);
    first.close_except(std::slice::from_ref(&b.path));
    let state = first.request("test/state", json!({}))?;
    assert_eq!(state["opened"].as_object().unwrap().len(), 1);
    assert!(
        !first
            .diagnostics()
            .contains_key(&storm_lsp::file_uri(&a.path)?)
    );
    let mut hub = Hub::default();
    hub.add("stopped", &["php"], Ok(first.clone()));
    hub.add("healthy", &["php"], Ok(second));
    first.stop();
    let completions = hub.completion(updated, 0)?;
    assert_eq!(completions[0]["label"], "alive");
    Ok(())
}

#[cfg(unix)]
#[test]
fn stop_drop_and_crash_release_descendants_and_allow_restart() -> Result<()> {
    for action in ["stop", "drop", "crash"] {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let peer = client(&root)?;
        if action == "crash" {
            let start = Instant::now();
            assert!(peer.request("test/crash", json!({})).is_err());
            ensure!(
                start.elapsed() < Duration::from_secs(3),
                "Crash held request until timeout"
            );
            assert!(!peer.is_alive());
        } else {
            peer.request("test/child", json!({}))?;
        }
        let pid = std::fs::read_to_string(root.join("child-pid"))?;
        if action == "stop" {
            peer.stop();
        }
        drop(peer);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let result = Command::new("ps")
                .args(["-o", "stat=", "-p", pid.trim()])
                .output()?;
            let state = String::from_utf8_lossy(&result.stdout);
            if !result.status.success() || state.trim().starts_with('Z') {
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "Descendant still running after {action}: {pid}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let restarted = client(&root)?;
        assert!(restarted.request("test/state", json!({})).is_ok());
    }
    Ok(())
}
