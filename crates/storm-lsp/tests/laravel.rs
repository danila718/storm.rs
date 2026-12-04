use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use storm_core::{DocumentId, DocumentSnapshot, DocumentVersion};
use storm_lsp::Hub;
#[test]
#[ignore = "requires local PHP, Phpactor, Laravel LSP and composer install in fixtures/laravel"]
fn real_php_and_laravel() -> Result<()> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/laravel")
        .canonicalize()?;
    let php = std::env::var_os("STORM_PHP").context("STORM_PHP")?;
    let phar = std::env::var_os("STORM_PHPACTOR").context("STORM_PHPACTOR")?;
    let laravel = std::env::var_os("STORM_LARAVEL_LSP").context("STORM_LARAVEL_LSP")?;
    let hub = Hub::start_profiles(
        &root,
        &[storm_lsp::Profile::Php, storm_lsp::Profile::Laravel],
        &storm_lsp::Tools {
            php: php.into(),
            phpactor: phar.into(),
            laravel: laravel.into(),
            rust_analyzer: "rust-analyzer".into(),
        },
    );
    ensure!(hub.servers.len() == 2, "{}", hub.summary());
    let base = std::fs::read_to_string(root.join("scenarios.php"))?;
    let snapshot = DocumentSnapshot {
        id: DocumentId(1),
        version: DocumentVersion(1),
        path: root.join("scenarios.php"),
        text: base.clone().into(),
    };
    hub.sync(std::slice::from_ref(&snapshot));
    for (needle, method) in [
        ("welcome'", "textDocument/definition"),
        ("app.name'", "textDocument/definition"),
        ("messages.greeting'", "textDocument/definition"),
        ("greeting();", "textDocument/definition"),
        ("posts();", "textDocument/definition"),
        ("active();", "textDocument/definition"),
    ] {
        let offset = base.find(needle).unwrap() + 2;
        let (line, character) = storm_lsp::utf16_position(&base, offset)?;
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let results = hub.request(
                &snapshot,
                method,
                json!({"position":{"line":line,"character":character}}),
            );
            eprintln!(
                "{needle}: {}",
                results
                    .iter()
                    .map(|r| format!("{} {}", r.server, r.value))
                    .collect::<Vec<_>>()
                    .join(" | ")
            );
            if results
                .iter()
                .any(|r| !r.value.is_null() && r.value.as_array().is_none_or(|a| !a.is_empty()))
            {
                break;
            }
            ensure!(Instant::now() < deadline, "No definition for {needle}");
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    let view_offset = base.find("view('welcome").unwrap() + 8;
    let (line, character) = storm_lsp::utf16_position(&base, view_offset)?;
    let views = hub.request(
        &snapshot,
        "textDocument/definition",
        json!({"position":{"line":line,"character":character}}),
    );
    ensure!(
        views
            .iter()
            .any(|r| r.value.to_string().contains("welcome.blade.php")),
        "No view definition"
    );
    let symbols = hub.request(&snapshot, "workspace/symbol", json!({"query":"User"}));
    ensure!(
        symbols
            .iter()
            .any(|r| r.value.to_string().contains("Models/User.php")),
        "No workspace symbol"
    );
    std::thread::sleep(Duration::from_secs(3));
    hub.sync(std::slice::from_ref(&snapshot));
    let diagnostics = hub.diagnostics(&snapshot);
    eprintln!("valid diagnostics: {}", json!(diagnostics));
    ensure!(
        !diagnostics
            .iter()
            .any(|d| d["severity"] == 1 || d["severity"] == 2),
        "False diagnostics: {}",
        json!(diagnostics)
    );
    let offset = base.find("greeting();").unwrap() + 2;
    let (line, character) = storm_lsp::utf16_position(&base, offset)?;
    let pos = json!({"line":line,"character":character});
    for (method, params) in [
        (
            "textDocument/references",
            json!({"position":pos,"context":{"includeDeclaration":true}}),
        ),
        ("textDocument/hover", json!({"position":pos})),
        (
            "textDocument/signatureHelp",
            json!({"position":{"line":line,"character":character+7}}),
        ),
        (
            "textDocument/rename",
            json!({"position":pos,"newName":"renamedGreeting"}),
        ),
    ] {
        let values = hub.request(&snapshot, method, params);
        eprintln!(
            "{method}: {}",
            values
                .iter()
                .map(|r| format!("{} {}", r.server, r.value))
                .collect::<Vec<_>>()
                .join(" | ")
        );
        ensure!(
            values
                .iter()
                .any(|r| !r.value.is_null() && r.value.as_array().is_none_or(|a| !a.is_empty())),
            "Empty {method}"
        );
        if method == "textDocument/rename" {
            let edit = &values.iter().find(|r| !r.value.is_null()).unwrap().value;
            let plan = storm_lsp::prepare_edit(&root, edit, |path| {
                Ok((
                    std::fs::read_to_string(path)?.into(),
                    (path == snapshot.path).then_some(1),
                ))
            })?;
            ensure!(plan.files.len() >= 2, "Expected multifile member rename");
        }
    }
    let offset = base.find("$greeting").unwrap() + 3;
    let (line, character) = storm_lsp::utf16_position(&base, offset)?;
    let renamed = hub.request(
        &snapshot,
        "textDocument/rename",
        json!({"position":{"line":line,"character":character},"newName":"renamedVariable"}),
    );
    let edit = &renamed
        .iter()
        .find(|r| !r.value.is_null())
        .context("No variable rename")?
        .value;
    let plan = storm_lsp::prepare_edit(&root, edit, |path| {
        Ok((
            std::fs::read_to_string(path)?.into(),
            (path == snapshot.path).then_some(1),
        ))
    })?;
    ensure!(
        plan.files.len() == 1
            && plan.files[0].after.contains("$renamedVariable")
            && plan.files[0].after.contains("->greeting()"),
        "Variable rename changed the method"
    );
    let model = DocumentSnapshot {
        id: DocumentId(3),
        version: DocumentVersion(1),
        path: root.join("app/Models/User.php"),
        text: std::fs::read_to_string(root.join("app/Models/User.php"))?.into(),
    };
    let symbols = hub.request(&model, "textDocument/documentSymbol", json!({}));
    ensure!(
        symbols
            .iter()
            .any(|r| r.value.as_array().is_some_and(|a| !a.is_empty())),
        "Missing model symbols"
    );
    let actions=hub.request(&model,"textDocument/codeAction",json!({"range":{"start":{"line":6,"character":1},"end":{"line":6,"character":1}},"context":{"diagnostics":[]}}));
    eprintln!(
        "code actions: {}",
        actions
            .iter()
            .map(|r| format!("{} {}", r.server, r.value))
            .collect::<Vec<_>>()
            .join(" | ")
    );
    ensure!(
        actions
            .iter()
            .any(|r| r.value.as_array().is_some_and(|a| !a.is_empty())),
        "Missing class code actions"
    );
    let action = actions
        .iter()
        .flat_map(|r| r.value.as_array().into_iter().flatten())
        .find(|a| a["command"]["command"] == "transform")
        .context("No previewable transform")?;
    let edit = hub
        .servers
        .iter()
        .find(|s| s.name == "Phpactor")
        .unwrap()
        .client
        .command_edit(action["command"].clone())?;
    let plan = storm_lsp::prepare_edit(&root, &edit, |path| {
        Ok((
            std::fs::read_to_string(path)?.into(),
            (path == model.path).then_some(1),
        ))
    })?;
    ensure!(!plan.files.is_empty(), "No code action edit");
    ensure!(
        std::fs::read_to_string(&model.path)?.as_str() == model.text.as_ref(),
        "Preview wrote to disk"
    );
    let blade = DocumentSnapshot {
        id: DocumentId(2),
        version: DocumentVersion(1),
        path: root.join("resources/views/welcome.blade.php"),
        text: "<x-al".into(),
    };
    let definition = DocumentSnapshot {
        text: "<x-alert />".into(),
        ..blade.clone()
    };
    let locations = hub.request(
        &definition,
        "textDocument/definition",
        json!({"position":{"line":0,"character":4}}),
    );
    ensure!(
        locations
            .iter()
            .any(|r| r.value.to_string().contains("components/alert.blade.php")),
        "No Blade component definition"
    );
    let blade = DocumentSnapshot {
        version: DocumentVersion(2),
        ..blade
    };
    let result = hub.completion(blade, 5)?;
    eprintln!("Blade component completion received");
    ensure!(
        result
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["label"].as_str().is_some_and(|s| s.contains("alert"))),
        "Missing Blade component"
    );
    for (index, (source, expected)) in [
        ("<?php route('wel", "welcome"),
        ("<?php view('wel", "welcome"),
        ("<?php config('app.na", "app.name"),
        ("<?php __('messages.gr", "messages.greeting"),
        (
            "<?php $user = new \\App\\Models\\User(); $user->pos",
            "posts",
        ),
        ("<?php \\App\\Models\\User::query()->act", "active"),
    ]
    .into_iter()
    .enumerate()
    {
        let doc = DocumentSnapshot {
            id: DocumentId(1),
            version: DocumentVersion(index as u64 + 2),
            path: snapshot.path.clone(),
            text: source.into(),
        };
        let result = hub.completion(doc, source.len())?;
        eprintln!("completion {expected}: {result}");
        ensure!(
            result
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["label"].as_str().is_some_and(|s| s.contains(expected))),
            "No completion {expected}"
        );
    }
    Ok(())
}
