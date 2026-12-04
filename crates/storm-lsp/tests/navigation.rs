use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use storm_core::{DocumentId, DocumentSnapshot, DocumentVersion};
use storm_lsp::{Client, Hub};

fn locations(responses: Vec<storm_lsp::Response>) -> Vec<(String, u64)> {
    fn collect(value: &Value, out: &mut Vec<(String, u64)>) {
        if let Some(array) = value.as_array() {
            for value in array {
                collect(value, out);
            }
            return;
        }
        if let Some(uri) = value
            .get("targetUri")
            .or_else(|| value.get("uri"))
            .and_then(Value::as_str)
        {
            let range = value
                .get("targetSelectionRange")
                .or_else(|| value.get("range"));
            if let Some(line) = range.and_then(|r| r["start"]["line"].as_u64()) {
                out.push((uri.to_string(), line));
            }
        }
    }
    let mut out = vec![];
    for response in responses {
        collect(&response.value, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

#[test]
#[ignore = "requires STORM_PHP and STORM_PHPACTOR"]
fn real_navigation_resolves_method_identity_and_unsaved_positions() -> Result<()> {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/navigation");
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    std::fs::create_dir(root.join("src"))?;
    for path in [
        "composer.json",
        "calls.php",
        "src/Mailer.php",
        "src/Logger.php",
    ] {
        std::fs::copy(source.join(path), root.join(path))?;
    }
    let php = std::env::var_os("STORM_PHP").context("STORM_PHP")?;
    let phpactor = std::env::var_os("STORM_PHPACTOR").context("STORM_PHPACTOR")?;
    let mut hub = Hub::default();
    hub.add(
        "Phpactor",
        &["php"],
        Client::start(&root, php.as_ref(), phpactor.as_ref()),
    );
    ensure!(hub.is_alive(), "{}", hub.summary());
    let mut docs = ["calls.php", "src/Mailer.php", "src/Logger.php"]
        .into_iter()
        .enumerate()
        .map(|(i, path)| {
            Ok(DocumentSnapshot {
                id: DocumentId(i as u64 + 1),
                version: DocumentVersion(1),
                path: root.join(path),
                text: std::fs::read_to_string(root.join(path))?.into(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    hub.sync(&docs);
    let calls_uri = storm_lsp::file_uri(&docs[0].path)?;
    let mailer_uri = storm_lsp::file_uri(&docs[1].path)?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let offset = docs[0].text.find("send('first')").unwrap() + 1;
        let (line, character) = storm_lsp::utf16_position(&docs[0].text, offset)?;
        let found = locations(hub.request(
            &docs[0],
            "textDocument/definition",
            json!({"position":{"line":line,"character":character}}),
        ));
        if found == vec![(mailer_uri.clone(), 6)] {
            break;
        }
        ensure!(Instant::now() < deadline, "Wrong definition: {found:?}");
        std::thread::sleep(Duration::from_millis(250));
    }
    let refs = locations(hub.request(
        &docs[1],
        "textDocument/references",
        json!({"position":{"line":6,"character":21},"context":{"includeDeclaration":false}}),
    ));
    ensure!(
        refs == vec![(calls_uri.clone(), 8), (calls_uri.clone(), 9)],
        "Wrong method usages: {refs:?}"
    );
    // Both files change only in memory: rename the symbol and move its lines.
    // Cross-file resolution must use didChange, including back-to-back updates.
    docs[0].text = docs[0]
        .text
        .replace("/* 😀 */", "// unsaved\n/* 😀 */")
        .replace("$mailer->send", "$mailer->deliver")
        .into();
    docs[1].text = docs[1]
        .text
        .replace(
            "    public function",
            "    // unsaved 😀\n    public function",
        )
        .replace("function send", "function deliver")
        .into();
    docs[0].version = DocumentVersion(2);
    docs[1].version = DocumentVersion(2);
    hub.sync(&docs);
    let offset = docs[0].text.find("deliver('first')").unwrap() + 1;
    let (line, character) = storm_lsp::utf16_position(&docs[0].text, offset)?;
    let found = locations(hub.request(
        &docs[0],
        "textDocument/definition",
        json!({"position":{"line":line,"character":character}}),
    ));
    ensure!(
        found == vec![(mailer_uri, 7)],
        "Definition ignored unsaved file: {found:?}"
    );
    let refs = locations(hub.request(
        &docs[1],
        "textDocument/references",
        json!({"position":{"line":7,"character":21},"context":{"includeDeclaration":false}}),
    ));
    ensure!(
        refs == vec![(calls_uri.clone(), 9), (calls_uri, 10)],
        "References ignored unsaved file: {refs:?}"
    );
    for server in hub.servers {
        server.client.stop();
    }
    Ok(())
}
