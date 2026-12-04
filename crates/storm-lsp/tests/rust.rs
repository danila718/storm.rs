use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use storm_core::{DocumentId, DocumentSnapshot, DocumentVersion, Settings};
use storm_lsp::{Hub, Profile, Tools};

fn position(doc: &DocumentSnapshot, needle: &str) -> Value {
    let offset = doc.text.find(needle).unwrap();
    let (line, character) = storm_lsp::utf16_position(&doc.text, offset).unwrap();
    json!({"line":line,"character":character})
}
fn wait(label: &str, mut predicate: impl FnMut() -> bool) {
    eprintln!("Waiting for {label}");
    let deadline = Instant::now() + Duration::from_secs(60);
    while !predicate() {
        assert!(
            Instant::now() < deadline,
            "rust-analyzer did not reach {label}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
#[ignore = "requires rust-analyzer and rust-src (rustup components)"]
fn real_rust_profile_navigation_completion_diagnostics_and_rename() -> Result<()> {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/rust");
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    std::fs::create_dir(root.join("src"))?;
    for path in ["Cargo.toml", "src/lib.rs", "src/greeting.rs"] {
        std::fs::copy(source.join(path), root.join(path))?;
    }
    let tools = Tools::from_settings(&Settings::default());
    let profiles = Profile::detect(&root, &[]);
    assert_eq!(profiles, [Profile::Rust]);
    let hub = Hub::start_profiles(&root, &profiles, &tools);
    ensure!(hub.is_alive(), "{}", hub.summary());
    assert_eq!(hub.servers.len(), 1);
    let mut docs: Vec<_> = ["src/lib.rs", "src/greeting.rs"]
        .iter()
        .enumerate()
        .map(|(i, path)| {
            Ok(DocumentSnapshot {
                id: DocumentId(i as u64 + 1),
                version: DocumentVersion(1),
                path: root.join(path),
                text: std::fs::read_to_string(root.join(path))?.into(),
            })
        })
        .collect::<Result<_>>()?;
    hub.sync(&docs);
    let definition = || {
        hub.request(
            &docs[0],
            "textDocument/definition",
            json!({"position":position(&docs[0], "greet(name)")}),
        )
    };
    let uri = storm_lsp::file_uri(&docs[1].path)?;
    wait("initial definition", || {
        definition()
            .iter()
            .any(|r| r.value.to_string().contains(&uri))
    });
    wait("hover after workspace indexing", || {
        hub.request(
            &docs[0],
            "textDocument/hover",
            json!({"position":position(&docs[0], "greet(name)")}),
        )
        .iter()
        .any(|r| r.value.to_string().contains("greet"))
    });
    let refs = hub.request(
        &docs[1],
        "textDocument/references",
        json!({"position":position(&docs[1], "greet("),"context":{"includeDeclaration":false}}),
    );
    ensure!(
        refs.iter().any(|r| r
            .value
            .to_string()
            .contains(&storm_lsp::file_uri(&docs[0].path).unwrap())),
        "Missing references"
    );
    let offset = docs[0].text.find("greet(name)").unwrap() + 3;
    let completion = hub.completion(docs[0].clone(), offset)?;
    ensure!(
        completion.as_array().is_some_and(|items| items
            .iter()
            .any(|v| v["label"].as_str().is_some_and(|s| s.starts_with("greet")))),
        "Missing completion: {completion}"
    );
    let rename = hub.request(
        &docs[1],
        "textDocument/rename",
        json!({"position":position(&docs[1], "greet("),"newName":"salute"}),
    );
    let edit = &rename
        .first()
        .ok_or_else(|| anyhow::anyhow!("Missing rename"))?
        .value;
    let plan = storm_lsp::prepare_edit(&root, edit, |path| {
        let doc = docs.iter().find(|doc| doc.path == path).unwrap();
        Ok((doc.text.clone(), Some(doc.version.0)))
    })?;
    assert_eq!(plan.files.len(), 2);
    for file in plan.files {
        let doc = docs.iter_mut().find(|doc| doc.path == file.path).unwrap();
        assert!(file.after.contains("salute"));
        doc.text = file.after;
        doc.version.0 += 1;
    }
    hub.sync(&docs);
    let definition = hub.request(
        &docs[0],
        "textDocument/definition",
        json!({"position":position(&docs[0], "salute(name)")}),
    );
    ensure!(
        definition
            .iter()
            .any(|r| r.value.to_string().contains(&uri)),
        "Unsaved rename lost definition"
    );
    docs[0].text = docs[0]
        .text
        .replace("salute(name)", "salute(missing_name)")
        .into();
    docs[0].version.0 += 1;
    hub.sync(&docs);
    // Type diagnostics come from cargo check, so save both buffers before didSave.
    for doc in &docs {
        std::fs::write(&doc.path, doc.text.as_bytes())?;
        hub.save(doc);
    }
    wait("cargo diagnostics after save", || {
        hub.diagnostics(&docs[0]).iter().any(|d| {
            d["message"]
                .as_str()
                .is_some_and(|s| s.contains("missing_name"))
        })
    });
    for server in &hub.servers {
        server.client.stop();
    }
    assert!(!hub.is_alive());
    let restarted = Hub::start_profiles(&root, &profiles, &tools);
    ensure!(restarted.is_alive(), "{}", restarted.summary());
    restarted.sync(&docs);
    wait("restarted diagnostics", || {
        restarted.diagnostics(&docs[0]).iter().any(|d| {
            d["message"]
                .as_str()
                .is_some_and(|s| s.contains("missing_name"))
        })
    });
    Ok(())
}
