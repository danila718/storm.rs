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
            let mut hub = Self::default();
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
        std::thread::scope(|scope| {
            let tasks: Vec<_> = self
                .servers
                .iter()
                .filter(|s| {
                    Self::accepts(s, &document.path)
                        && s.client.is_alive()
                        && s.client.supports(method)
                })
                .map(|s| {
                    let params = params.clone();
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
        })
    }
    pub fn completion(&self, document: DocumentSnapshot, offset: usize) -> Result<Value> {
        let (line, character) = crate::utf16_position(&document.text, offset)?;
        let responses = self.request(
            &document,
            "textDocument/completion",
            json!({"position":{"line":line,"character":character},"context":{"triggerKind":1}}),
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
            .collect()
    }
}
