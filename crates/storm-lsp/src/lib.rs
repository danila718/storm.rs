//! Small stdio LSP client for the vertical prototype. Protocol I/O never runs on the UI thread.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use storm_core::DocumentSnapshot;
use url::Url;

type Reply = Result<Value, String>;
struct Shared {
    input: mpsc::SyncSender<Vec<u8>>,
    pending: Mutex<HashMap<u64, mpsc::Sender<Reply>>>,
    alive: AtomicBool,
}
struct Process(Option<Child>);
impl Drop for Process {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            thread::spawn(move || {
                let _ = child.kill();
                let _ = child.wait();
            });
        }
    }
}
struct Inner {
    shared: Arc<Shared>,
    _process: Process,
    next_id: AtomicU64,
    incremental: AtomicBool,
    document: Mutex<Option<DocumentSnapshot>>,
}
#[derive(Clone)]
pub struct Client(Arc<Inner>);

impl Client {
    /// Call on a background executor after the user trusts the project.
    pub fn start(root: &Path, php: &Path, phpactor: &Path) -> Result<Self> {
        let mut command = if phpactor.extension().is_some_and(|ext| ext == "phar") {
            let mut command = Command::new(php);
            command.arg(phpactor);
            command
        } else {
            Command::new(phpactor)
        };
        let mut child = command
            .arg("language-server")
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("Cannot start Phpactor; configure php_executable and phpactor_executable")?;
        let mut input = child.stdin.take().context("Missing Phpactor stdin")?;
        let output = child.stdout.take().context("Missing Phpactor stdout")?;
        let mut stderr = child.stderr.take().context("Missing Phpactor stderr")?;
        let process = Process(Some(child));
        let (input_tx, input_rx) = mpsc::sync_channel::<Vec<u8>>(64);
        thread::Builder::new()
            .name("storm-lsp-writer".into())
            .spawn(move || {
                while let Ok(bytes) = input_rx.recv() {
                    if write!(input, "Content-Length: {}\r\n\r\n", bytes.len())
                        .and_then(|_| input.write_all(&bytes))
                        .and_then(|_| input.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
        let shared = Arc::new(Shared {
            input: input_tx,
            pending: Mutex::new(HashMap::new()),
            alive: AtomicBool::new(true),
        });
        let reader_shared = shared.clone();
        thread::Builder::new()
            .name("storm-lsp-reader".into())
            .spawn(move || {
                let result = read_loop(BufReader::new(output), &reader_shared);
                reader_shared.alive.store(false, Ordering::Release);
                let error = result
                    .err()
                    .map(|e| format!("{e:#}"))
                    .unwrap_or_else(|| "Language server exited".into());
                for (_, sender) in reader_shared.pending.lock().unwrap().drain() {
                    let _ = sender.send(Err(error.clone()));
                }
                tracing::info!(%error, "Phpactor transport stopped");
            })?;
        thread::Builder::new().name("storm-lsp-stderr".into()).spawn(move || {
            let mut buffer = [0; 4096];
            while let Ok(count) = stderr.read(&mut buffer) {
                if count == 0 { break; }
                tracing::debug!(message = %String::from_utf8_lossy(&buffer[..count]), "Phpactor stderr");
            }
        })?;
        let client = Self(Arc::new(Inner {
            shared,
            _process: process,
            next_id: AtomicU64::new(1),
            incremental: AtomicBool::new(false),
            document: Mutex::new(None),
        }));
        let uri = file_uri(root)?;
        let result = client.request("initialize", json!({
            "processId": std::process::id(), "rootUri": uri,
            "workspaceFolders": [{"uri": uri, "name": root.file_name().unwrap_or_default().to_string_lossy()}],
            "capabilities": {
                "general":{"positionEncodings":["utf-16"]},
                "textDocument":{"completion":{"completionItem":{"snippetSupport":false}}},
                "workspace":{"configuration":true, "workspaceFolders":true}
            },
            "clientInfo":{"name":"storm.rs","version":"0.1.0"}
        }))?;
        ensure!(
            result
                .pointer("/capabilities/positionEncoding")
                .and_then(Value::as_str)
                .unwrap_or("utf-16")
                == "utf-16",
            "Phpactor selected an unsupported position encoding"
        );
        let sync = result
            .pointer("/capabilities/textDocumentSync")
            .context("Server does not advertise document synchronization")?;
        let kind = sync
            .as_u64()
            .or_else(|| sync.get("change").and_then(Value::as_u64))
            .unwrap_or(0);
        ensure!(
            matches!(kind, 1 | 2),
            "Server does not support document changes"
        );
        client.0.incremental.store(kind == 2, Ordering::Release);
        client.notify("initialized", json!({}))?;
        tracing::info!("Phpactor initialized");
        Ok(client)
    }

    pub fn is_alive(&self) -> bool {
        self.0.shared.alive.load(Ordering::Acquire)
    }

    pub fn completion(&self, document: DocumentSnapshot, offset: usize) -> Result<Value> {
        let (line, character) = utf16_position(&document.text, offset)?;
        let mut current = self.0.document.lock().unwrap();
        let uri = file_uri(&document.path)?;
        if let Some(previous) = current.as_ref() {
            if previous.id == document.id {
                ensure!(
                    document.version >= previous.version,
                    "Obsolete completion request"
                );
                if document.text != previous.text {
                    // A whole-document range is a valid incremental edit. Phpactor
                    // registers its incremental listener when it advertises kind 2.
                    let change = if self.0.incremental.load(Ordering::Acquire) {
                        let (line, character) =
                            utf16_position(&previous.text, previous.text.len())?;
                        json!({"range":{"start":{"line":0,"character":0},"end":{"line":line,"character":character}}, "text":document.text.as_ref()})
                    } else {
                        json!({"text":document.text.as_ref()})
                    };
                    self.notify(
                        "textDocument/didChange",
                        json!({
                            "textDocument":{"uri":uri,"version":document.version.0},
                            "contentChanges":[change]
                        }),
                    )?;
                }
            } else {
                self.notify(
                    "textDocument/didClose",
                    json!({"textDocument":{"uri":file_uri(&previous.path)?}}),
                )?;
                self.open(&document, &uri)?;
            }
        } else {
            self.open(&document, &uri)?;
        }
        *current = Some(document);
        let value = self.request(
            "textDocument/completion",
            json!({
                "textDocument":{"uri":uri}, "position":{"line":line,"character":character},
                "context":{"triggerKind":1}
            }),
        )?;
        Ok(if value.is_null() { json!([]) } else { value })
    }

    fn open(&self, document: &DocumentSnapshot, uri: &str) -> Result<()> {
        self.notify("textDocument/didOpen", json!({"textDocument":{
            "uri":uri,"languageId":"php","version":document.version.0,"text":document.text.as_ref()
        }}))
    }
    fn notify(&self, method: &str, params: Value) -> Result<()> {
        send(
            &self.0.shared,
            &json!({"jsonrpc":"2.0","method":method,"params":params}),
        )
    }
    fn request(&self, method: &str, params: Value) -> Result<Value> {
        ensure!(self.is_alive(), "Phpactor is not running");
        let id = self.0.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::channel();
        self.0.shared.pending.lock().unwrap().insert(id, sender);
        if let Err(error) = send(
            &self.0.shared,
            &json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
        ) {
            self.0.shared.pending.lock().unwrap().remove(&id);
            return Err(error);
        }
        let result = receiver.recv_timeout(Duration::from_secs(20));
        self.0.shared.pending.lock().unwrap().remove(&id);
        match result {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => bail!("{error}"),
            Err(_) => {
                let _ = self.notify("$/cancelRequest", json!({"id":id}));
                bail!("Phpactor request timed out: {method}")
            }
        }
    }
}

fn send(shared: &Shared, value: &Value) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    shared
        .input
        .try_send(bytes)
        .context("Phpactor write queue is full or closed")
}
fn read_loop(mut reader: impl BufRead, shared: &Shared) -> Result<()> {
    while let Some(value) = read_message(&mut reader)? {
        if let Some(method) = value.get("method").and_then(Value::as_str) {
            if let Some(id) = value.get("id") {
                let response = match method {
                    "workspace/configuration" => json!({"jsonrpc":"2.0","id":id,"result":
                        value.pointer("/params/items").and_then(Value::as_array).map(|items|vec![Value::Null;items.len()]).unwrap_or_default()}),
                    "window/workDoneProgress/create"
                    | "client/registerCapability"
                    | "client/unregisterCapability" => {
                        json!({"jsonrpc":"2.0","id":id,"result":null})
                    }
                    _ => {
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unsupported client request"}})
                    }
                };
                send(shared, &response)?;
            }
        } else if let Some(id) = value.get("id").and_then(Value::as_u64)
            && let Some(sender) = shared.pending.lock().unwrap().remove(&id)
        {
            let result = match value.get("error") {
                Some(error) => Err(format!("Language server: {error}")),
                None => Ok(value.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = sender.send(result);
        }
    }
    Ok(())
}
fn read_message(reader: &mut impl BufRead) -> Result<Option<Value>> {
    let mut length = None;
    let mut header_size = 0;
    loop {
        let mut line = String::new();
        let count = reader.take(8193).read_line(&mut line)?;
        if count == 0 {
            ensure!(header_size == 0, "Truncated LSP header");
            return Ok(None);
        }
        header_size += count;
        ensure!(header_size <= 8192, "LSP header too large");
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("Content-Length")
        {
            length = Some(value.trim().parse::<usize>()?);
        }
    }
    let length = length.context("Missing Content-Length")?;
    ensure!(length <= 16 * 1024 * 1024, "LSP response too large");
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes)?;
    Ok(Some(serde_json::from_slice(&bytes)?))
}
fn file_uri(path: &Path) -> Result<String> {
    Ok(Url::from_file_path(path)
        .map_err(|_| anyhow::anyhow!("Expected absolute path"))?
        .to_string())
}
pub fn utf16_position(text: &str, offset: usize) -> Result<(u32, u32)> {
    ensure!(text.is_char_boundary(offset), "Invalid UTF-8 byte offset");
    let before = text.get(..offset).context("Offset outside document")?;
    let line = before.bytes().filter(|byte| *byte == b'\n').count() as u32;
    let column = before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .encode_utf16()
        .count() as u32;
    Ok((line, column))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    #[test]
    fn framing_uses_byte_lengths_and_handles_multiple_messages() -> Result<()> {
        let body = r#"{"id":1,"result":"😀"}"#;
        let message = format!("Content-Length: {}\r\n\r\n{}", body.len(), body);
        let mut stream = std::io::Cursor::new(format!("{message}{message}"));
        assert_eq!(read_message(&mut stream)?.unwrap()["result"], "😀");
        assert!(read_message(&mut stream)?.is_some());
        assert!(read_message(&mut stream)?.is_none());
        assert!(read_message(&mut std::io::Cursor::new("Content-Length: 99\r\n\r\n{}")).is_err());
        Ok(())
    }
    #[test]
    fn positions_count_utf16_not_utf8_or_unicode_scalars() -> Result<()> {
        let text = "<?php\r\n// 😀 é";
        assert_eq!(utf16_position(text, text.len())?, (1, 7));
        assert!(utf16_position("😀", 1).is_err());
        Ok(())
    }
    #[test]
    #[ignore = "requires STORM_PHP and STORM_PHPACTOR; runs a real language server"]
    fn real_phpactor_completion() -> Result<()> {
        let root = tempfile::tempdir()?;
        let root = root.path().canonicalize()?;
        let php = PathBuf::from(std::env::var("STORM_PHP")?);
        let phar = PathBuf::from(std::env::var("STORM_PHPACTOR")?);
        let path = root.join("test.php");
        let text = "<?php\nclass Greeting { public function sayHello(): string { return 'hello'; } }\n$greeting = new Greeting();\n$greeting->say";
        std::fs::write(&path, text)?;
        let client = Client::start(&root, &php, &phar)?;
        let value = client.completion(
            DocumentSnapshot {
                id: storm_core::DocumentId(1),
                version: storm_core::DocumentVersion(1),
                path: path.clone(),
                text: text.into(),
            },
            text.len(),
        )?;
        let items = value
            .as_array()
            .or_else(|| value.get("items").and_then(Value::as_array))
            .context("No completion items")?;
        assert!(
            items.iter().any(|item| item["label"]
                .as_str()
                .is_some_and(|label| label.contains("sayHello"))),
            "{value}"
        );
        let changed = text
            .replace("sayHello", "sayGoodbye")
            .replace("\n$greeting->", "\n/* 😀 */ $greeting->");
        let updated = DocumentSnapshot {
            id: storm_core::DocumentId(1),
            version: storm_core::DocumentVersion(2),
            path,
            text: changed.clone().into(),
        };
        // Phpactor's WorkspaceIndex debounces class updates for 1000 ms.
        // Request again while it catches up; never save the changed text to disk.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let value = client.completion(updated.clone(), changed.len())?;
            let items = value
                .as_array()
                .or_else(|| value.get("items").and_then(Value::as_array))
                .context("No updated items")?;
            if items.iter().any(|item| item["label"] == "sayGoodbye") {
                assert!(
                    !items.iter().any(|item| item["label"] == "sayHello"),
                    "{value}"
                );
                break;
            }
            ensure!(
                std::time::Instant::now() < deadline,
                "Phpactor did not reflect the unsaved edit: {value}"
            );
            thread::sleep(Duration::from_millis(100));
        }
        let stale = DocumentSnapshot {
            version: storm_core::DocumentVersion(1),
            ..updated
        };
        assert!(client.completion(stale, changed.len()).is_err());
        Ok(())
    }
}
