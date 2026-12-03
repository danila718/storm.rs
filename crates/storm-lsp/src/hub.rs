use crate::{Client, file_uri};
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Command,
};
use storm_core::DocumentSnapshot;

pub fn language_id(path: &Path) -> &'static str {
    if path.to_string_lossy().ends_with(".blade.php") {
        "blade"
    } else {
        match path.extension().and_then(|s| s.to_str()) {
            Some("php") => "php",
            Some("rs") => "rust",
            _ => "plaintext",
        }
    }
}
#[derive(Clone)]
pub struct Server {
    pub name: String,
    pub languages: Vec<String>,
    pub client: Client,
}
#[derive(Clone, Default)]
pub struct Hub {
    pub root: Option<PathBuf>,
    known_scope_diagnostics:
        std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<(PathBuf, u64, String)>>>,
    documents: std::sync::Arc<std::sync::Mutex<Vec<DocumentSnapshot>>>,
    pub servers: Vec<Server>,
    pub failures: Vec<String>,
}
#[derive(Clone)]
pub struct Response {
    pub server: String,
    pub value: Value,
}
impl Hub {
    pub fn start(root: &Path, php: &Path, phpactor: &Path, laravel: &Path) -> Self {
        std::thread::scope(|scope| {
            let php_task = scope.spawn(|| Client::start(root, php, phpactor));
            let laravel_task = root.join("artisan").is_file().then(|| {
                scope.spawn(|| {
                    let mut command = if laravel.extension().is_some_and(|s| s == "phar") {
                        let mut c = Command::new(php);
                        c.arg(laravel);
                        c
                    } else {
                        Command::new(laravel)
                    };
                    command.arg("--no-ansi");
                    Client::spawn(
                        root,
                        command,
                        json!({"phpCommand":[php],"pestGenerateDocBlocks":false}),
                    )
                })
            });
            let mut hub = Self {
                root: root.join("artisan").is_file().then(|| root.to_path_buf()),
                ..Self::default()
            };
            hub.add("Phpactor", &["php"], php_task.join().unwrap());
            if let Some(task) = laravel_task {
                hub.add("Laravel", &["php", "blade"], task.join().unwrap());
            }
            hub
        })
    }
    pub fn add(&mut self, name: &str, languages: &[&str], client: Result<Client>) {
        match client {
            Ok(client) => self.servers.push(Server {
                name: name.into(),
                languages: languages.iter().map(|s| (*s).into()).collect(),
                client,
            }),
            Err(error) => self.failures.push(format!("{name}: {error:#}")),
        }
    }
    pub fn summary(&self) -> String {
        self.servers
            .iter()
            .map(|s| {
                format!(
                    "{} {}",
                    s.name,
                    if s.client.is_alive() {
                        "ready"
                    } else {
                        "stopped"
                    }
                )
            })
            .chain(self.failures.iter().cloned())
            .collect::<Vec<_>>()
            .join(" · ")
    }
    pub fn is_alive(&self) -> bool {
        self.servers.iter().any(|s| s.client.is_alive())
    }
    pub fn accepts(server: &Server, path: &Path) -> bool {
        server.languages.iter().any(|s| s == language_id(path))
    }
    pub fn sync(&self, documents: &[DocumentSnapshot]) {
        *self.documents.lock().unwrap() = documents.to_vec();
        for server in &self.servers {
            let paths: Vec<PathBuf> = documents
                .iter()
                .filter(|d| Self::accepts(server, &d.path))
                .map(|d| d.path.clone())
                .collect();
            server.client.close_except(&paths);
            for document in documents.iter().filter(|d| Self::accepts(server, &d.path)) {
                if let Err(error) = server.client.sync(document) {
                    tracing::debug!(%error, server=%server.name, "Document sync skipped");
                }
            }
        }
        let mut proven = std::collections::BTreeSet::new();
        if let Some(root) = &self.root {
            for server in self.servers.iter().filter(|s| s.name == "Phpactor") {
                let diagnostics = server.client.diagnostics();
                for document in documents {
                    let Ok(uri) = file_uri(&document.path) else {
                        continue;
                    };
                    let Some(params) = diagnostics
                        .get(&uri)
                        .filter(|p| p["version"].as_u64() == Some(document.version.0))
                    else {
                        continue;
                    };
                    for d in params["diagnostics"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|d| {
                            d["code"] == "worse.missing_member_magic"
                                && d["message"].as_str().is_some_and(|s| {
                                    s.contains("Illuminate\\Database\\Eloquent\\Builder<")
                                })
                        })
                    {
                        let position = json!({"line":d["range"]["start"]["line"],"character":d["range"]["start"]["character"].as_u64().unwrap_or(0)+1});
                        if crate::laravel::supplement(
                            root,
                            document,
                            "textDocument/definition",
                            &json!({"position":position}),
                            documents,
                        )
                        .ok()
                        .flatten()
                        .is_some()
                        {
                            proven.insert((
                                document.path.clone(),
                                document.version.0,
                                d["range"].to_string(),
                            ));
                        }
                    }
                }
            }
        }
        *self.known_scope_diagnostics.lock().unwrap() = proven;
    }
    pub fn save(&self, document: &DocumentSnapshot) {
        for server in self
            .servers
            .iter()
            .filter(|s| Self::accepts(s, &document.path))
        {
            let _ = server.client.did_save(document);
        }
    }
    /// Independent requests keep a failed server from hiding another server's results.
    pub fn request(
        &self,
        document: &DocumentSnapshot,
        method: &str,
        params: Value,
    ) -> Vec<Response> {
        let mut responses: Vec<Response> = std::thread::scope(|scope| {
            let tasks: Vec<_> = self
                .servers
                .iter()
                .filter(|s| {
                    Self::accepts(s, &document.path)
                        && s.client.is_alive()
                        && s.client.supports(method)
                })
                .map(|s| {
                    let mut params = params.clone();
                    if method == "textDocument/codeAction"
                        && let Some(diagnostics) = params
                            .pointer_mut("/context/diagnostics")
                            .and_then(Value::as_array_mut)
                    {
                        diagnostics
                            .retain(|d| d["source"].as_str().is_none_or(|source| source == s.name));
                    }

                    scope.spawn(move || (s, s.client.document_request(document, method, params)))
                })
                .collect();
            tasks
                .into_iter()
                .filter_map(|task| {
                    let (server, result) = task.join().unwrap();
                    match result {
                        Ok(value) => Some(Response {
                            server: server.name.clone(),
                            value,
                        }),
                        Err(error) => {
                            tracing::warn!(%error,server=%server.name,method,"LSP request failed");
                            None
                        }
                    }
                })
                .collect()
        });
        if let Some(root) = &self.root
            && let Ok(Some(value)) = crate::laravel::supplement(
                root,
                document,
                method,
                &params,
                &self.documents.lock().unwrap(),
            )
        {
            responses.push(Response {
                server: "Laravel scopes (Storm)".into(),
                value,
            });
        }
        responses
    }
    pub fn completion(&self, document: DocumentSnapshot, offset: usize) -> Result<Value> {
        let (line, character) = crate::utf16_position(&document.text, offset)?;
        let request_character = if language_id(&document.path) == "blade" {
            let before = &document.text[..offset];
            before
                .rsplit('<')
                .next()
                .filter(|tail| {
                    tail.starts_with("x-")
                        && tail
                            .chars()
                            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '.' | ':'))
                })
                .map(|tail| character - (tail.encode_utf16().count() as u32 - 2))
                .unwrap_or(character)
        } else {
            character
        };
        let responses = self.request(
            &document,
            "textDocument/completion",
            json!({"position":{"line":line,"character":request_character},"context":{"triggerKind":1}}),
        );
        let mut items = Vec::new();
        for response in responses {
            if let Some(values) = response
                .value
                .as_array()
                .or_else(|| response.value["items"].as_array())
            {
                for value in values {
                    let mut value = value.clone();
                    if request_character != character
                        && value["textEdit"]["range"]["end"]
                            == json!({"line":line,"character":request_character})
                    {
                        value["textEdit"]["range"]["end"]["character"] = json!(character);
                    }

                    let detail = value["detail"].as_str().unwrap_or_default();
                    value["detail"] = json!(format!("{} · {detail}", response.server));
                    if !items.iter().any(|v: &Value| {
                        v["label"] == value["label"] && v["textEdit"] == value["textEdit"]
                    }) {
                        items.push(value);
                    }
                }
            }
        }
        Ok(json!(items))
    }
    pub fn diagnostics(&self, document: &DocumentSnapshot) -> Vec<Value> {
        let Ok(uri) = file_uri(&document.path) else {
            return vec![];
        };
        self.servers
            .iter()
            .filter(|s| s.client.is_alive())
            .flat_map(|s| {
                let diagnostics = s.client.diagnostics();
                let Some(params) = diagnostics
                    .get(&uri)
                    .filter(|p| p["version"].as_u64() == Some(document.version.0))
                else {
                    return vec![];
                };
                params["diagnostics"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|d| {
                        let mut d = d.clone();
                        d["source"] = json!(s.name);
                        d
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|d| {
                !(d["source"] == "Phpactor"
                    && d["code"] == "worse.missing_member_magic"
                    && self.known_scope_diagnostics.lock().unwrap().contains(&(
                        document.path.clone(),
                        document.version.0,
                        d["range"].to_string(),
                    )))
            })
            .collect()
    }
}
