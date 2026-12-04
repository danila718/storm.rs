//! Stdio LSP transport. Blocking work belongs on a background executor.
mod edits;
mod hub;
mod laravel;
mod profiles;
use anyhow::{Context, Result, bail, ensure};
pub use edits::*;
pub use hub::*;
pub use profiles::{Profile, Tools};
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
    time::{Duration, Instant},
};
use storm_core::DocumentSnapshot;
use url::Url;

type Reply = Result<Value, String>;
struct Shared {
    input: mpsc::SyncSender<Vec<u8>>,
    pending: Mutex<HashMap<u64, mpsc::Sender<Reply>>>,
    documents: Mutex<HashMap<String, DocumentSnapshot>>,
    latest_versions:
        Mutex<HashMap<std::path::PathBuf, (storm_core::DocumentId, storm_core::DocumentVersion)>>,
    diagnostics: Mutex<HashMap<String, Value>>,
    captured_edits: Mutex<Option<Vec<Value>>>,
    alive: AtomicBool,
}
struct Process(Option<Child>);
impl Drop for Process {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            storm_platform::process::terminate_group(&mut child);
            thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}
struct Inner {
    shared: Arc<Shared>,
    _process: Mutex<Process>,
    next_id: AtomicU64,
    incremental: AtomicBool,
    phpactor_compat: AtomicBool,
    capabilities: Mutex<Value>,
    command_gate: Mutex<()>,
}
#[derive(Clone)]
pub struct Client(Arc<Inner>);
impl Client {
    pub fn start(root: &Path, php: &Path, phpactor: &Path) -> Result<Self> {
        let mut command = if phpactor.extension().is_some_and(|ext| ext == "phar") {
            let mut command = Command::new(php);
            command.arg(phpactor);
            command
        } else {
            Command::new(phpactor)
        };
        command.arg("language-server");
        // Phpactor's workspace-index throttle retains only the last pending document.
        // Syncing several unsaved buffers can otherwise leave cross-file definitions stale.
        // Storm already debounces didChange; index each delivered revision immediately.
        let client = Self::spawn(
            root,
            command,
            json!({
                "language_server_worse_reflection.workspace_index.update_interval": 0,
                // Session-only: never let extension suggestions create .phpactor.json.
                "language_server_configuration.auto_config": false,
            }),
        )?;
        client.0.phpactor_compat.store(true, Ordering::Release);
        Ok(client)
    }
    /// Call only after project trust, on a background executor.
    pub fn spawn(root: &Path, mut command: Command, initialization_options: Value) -> Result<Self> {
        storm_platform::configure_tool(&mut command);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = command
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| {
                format!(
                    "Cannot start language server using {}",
                    command.get_program().to_string_lossy()
                )
            })?;
        let mut input = child.stdin.take().context("Missing server stdin")?;
        let output = child.stdout.take().context("Missing server stdout")?;
        let mut stderr = child.stderr.take().context("Missing server stderr")?;
        let process = Process(Some(child));
        let (input_tx, input_rx) = mpsc::sync_channel::<Vec<u8>>(256);
        let shared = Arc::new(Shared {
            input: input_tx,
            pending: Mutex::new(HashMap::new()),
            documents: Mutex::new(HashMap::new()),
            latest_versions: Mutex::new(HashMap::new()),
            diagnostics: Mutex::new(HashMap::new()),
            captured_edits: Mutex::new(None),
            alive: AtomicBool::new(true),
        });
        let writer_shared = Arc::downgrade(&shared);
        thread::Builder::new()
            .name("storm-lsp-writer".into())
            .spawn(move || {
                while let Ok(bytes) = input_rx.recv() {
                    if write!(input, "Content-Length: {}\r\n\r\n", bytes.len())
                        .and_then(|_| input.write_all(&bytes))
                        .and_then(|_| input.flush())
                        .is_err()
                    {
                        if let Some(shared) = writer_shared.upgrade() {
                            shared.alive.store(false, Ordering::Release);
                        }
                        break;
                    }
                }
            })?;
        let reader_shared = shared.clone();
        thread::Builder::new()
            .name("storm-lsp-reader".into())
            .spawn(move || {
                let result = read_loop(BufReader::new(output), &reader_shared);
                reader_shared.alive.store(false, Ordering::Release);
                reader_shared.diagnostics.lock().unwrap().clear();
                let error = result
                    .err()
                    .map(|e| format!("{e:#}"))
                    .unwrap_or_else(|| "Language server exited".into());
                for (_, sender) in reader_shared.pending.lock().unwrap().drain() {
                    let _ = sender.send(Err(error.clone()));
                }
                tracing::info!(%error, "LSP transport stopped");
            })?;
        thread::Builder::new().name("storm-lsp-stderr".into()).spawn(move || {
            let mut buffer = [0; 4096];
            while let Ok(count) = stderr.read(&mut buffer) {
                if count == 0 { break; }
                tracing::debug!(message = %String::from_utf8_lossy(&buffer[..count]), "LSP stderr");
            }
        })?;
        let client = Self(Arc::new(Inner {
            shared,
            _process: Mutex::new(process),
            next_id: AtomicU64::new(1),
            incremental: AtomicBool::new(false),
            phpactor_compat: AtomicBool::new(false),
            capabilities: Mutex::new(Value::Null),
            command_gate: Mutex::new(()),
        }));
        // A crashed server can leave descendants holding stdout open. Watch the
        // actual child as well as EOF, and release requests/children in that case.
        let weak = Arc::downgrade(&client.0);
        thread::Builder::new()
            .name("storm-lsp-process".into())
            .spawn(move || {
                while let Some(inner) = weak.upgrade() {
                    if !inner.shared.alive.load(Ordering::Acquire) {
                        break;
                    }
                    let exited = inner
                        ._process
                        .lock()
                        .unwrap()
                        .0
                        .as_mut()
                        .is_none_or(|child| child.try_wait().is_ok_and(|status| status.is_some()));
                    if exited {
                        Client(inner).stop();
                        break;
                    }
                    drop(inner);
                    thread::sleep(Duration::from_millis(100));
                }
            })?;
        let uri = file_uri(root)?;
        let result = client.request("initialize", json!({
            "processId":std::process::id(), "rootUri":uri,
            "workspaceFolders":[{"uri":uri,"name":root.file_name().unwrap_or_default().to_string_lossy()}],
            "initializationOptions":initialization_options,
            "capabilities":{
                "general":{"positionEncodings":["utf-16"]},
                "textDocument":{
                    "completion":{"completionItem":{"snippetSupport":false}},
                    "hover":{"contentFormat":["markdown","plaintext"]},
                    "publishDiagnostics":{"versionSupport":true},
                    "codeAction":{"codeActionLiteralSupport":{"codeActionKind":{"valueSet":["quickfix","refactor","source"]}}},
                    "rename":{"prepareSupport":true}},
                "workspace":{"configuration":true,"workspaceFolders":true,
                    "workspaceEdit":{"documentChanges":true,"failureHandling":"transactional"}}},
            "clientInfo":{"name":"storm.rs","version":"0.1.0"}
        }))?;
        ensure!(
            result
                .pointer("/capabilities/positionEncoding")
                .and_then(Value::as_str)
                .unwrap_or("utf-16")
                == "utf-16",
            "Unsupported position encoding"
        );
        let sync = &result["capabilities"]["textDocumentSync"];
        let kind = sync
            .as_u64()
            .or_else(|| sync.get("change").and_then(Value::as_u64))
            .unwrap_or(0);
        ensure!(
            matches!(kind, 1 | 2),
            "Server does not support document changes"
        );
        client.0.incremental.store(kind == 2, Ordering::Release);
        *client.0.capabilities.lock().unwrap() = result["capabilities"].clone();
        client.notify("initialized", json!({}))?;
        Ok(client)
    }

    /// User-selected Phpactor transformations return an applyEdit request. Capture
    /// it, decline immediate application, and let the host preview it normally.
    pub fn command_edit(&self, command: Value) -> Result<Value> {
        ensure!(
            self.0.phpactor_compat.load(Ordering::Acquire) && command["command"] == "transform",
            "This server command has no preview adapter"
        );
        ensure!(
            self.0.capabilities.lock().unwrap()["executeCommandProvider"]["commands"]
                .as_array()
                .is_some_and(|commands| commands.iter().any(|c| c == "transform")),
            "Server does not advertise transform"
        );
        let _guard = self.0.command_gate.lock().unwrap();
        *self.0.shared.captured_edits.lock().unwrap() = Some(Vec::new());
        let result = self.request("workspace/executeCommand", command);
        let mut edits = self
            .0
            .shared
            .captured_edits
            .lock()
            .unwrap()
            .take()
            .unwrap_or_default();
        if edits.is_empty() {
            result?;
            bail!("Command did not return a previewable edit");
        }
        ensure!(
            edits.len() == 1,
            "Command returned multiple dependent edits"
        );
        let mut edit = edits.remove(0);
        normalize_phpactor_closed_versions(&mut edit, &self.0.shared.documents.lock().unwrap());
        Ok(edit)
    }
    pub fn stop(&self) {
        let _ = self.notify("exit", json!({}));
        self.0.shared.alive.store(false, Ordering::Release);
        self.0.shared.diagnostics.lock().unwrap().clear();
        for (_, sender) in self.0.shared.pending.lock().unwrap().drain() {
            let _ = sender.send(Err("Language server stopped".into()));
        }
        let process = std::mem::replace(&mut *self.0._process.lock().unwrap(), Process(None));
        drop(process);
    }
    pub fn is_alive(&self) -> bool {
        self.0.shared.alive.load(Ordering::Acquire)
    }
    pub fn supports(&self, method: &str) -> bool {
        let key = match method {
            "textDocument/completion" => "completionProvider",
            "textDocument/hover" => "hoverProvider",
            "textDocument/definition" => "definitionProvider",
            "textDocument/references" => "referencesProvider",
            "textDocument/signatureHelp" => "signatureHelpProvider",
            "textDocument/documentSymbol" => "documentSymbolProvider",
            "workspace/symbol" => "workspaceSymbolProvider",
            "textDocument/rename" | "textDocument/prepareRename" => "renameProvider",
            "textDocument/codeAction" | "codeAction/resolve" => "codeActionProvider",
            _ => return false,
        };
        let caps = self.0.capabilities.lock().unwrap();
        !caps[key].is_null() && caps[key] != false
    }
    /// Metadata-only invalidation is safe on the UI thread; blocked requests
    /// stop without waiting for the background synchronization queue.
    pub fn invalidate(
        &self,
        path: &Path,
        id: storm_core::DocumentId,
        version: storm_core::DocumentVersion,
    ) {
        self.0
            .shared
            .latest_versions
            .lock()
            .unwrap()
            .entry(path.to_path_buf())
            .and_modify(|current| {
                if id.0 > current.0.0 || (id == current.0 && version > current.1) {
                    *current = (id, version);
                }
            })
            .or_insert((id, version));
    }
    fn current_version(&self, doc: &DocumentSnapshot) -> bool {
        self.0
            .shared
            .latest_versions
            .lock()
            .unwrap()
            .get(&doc.path)
            .is_none_or(|(id, version)| {
                id.0 < doc.id.0 || (*id == doc.id && *version <= doc.version)
            })
    }
    pub fn sync(&self, document: &DocumentSnapshot) -> Result<()> {
        ensure!(self.is_alive(), "Language server is not running");
        ensure!(self.current_version(document), "Obsolete document revision");
        let uri = file_uri(&document.path)?;
        let mut docs = self.0.shared.documents.lock().unwrap();
        if docs
            .get(&uri)
            .is_some_and(|previous| previous.id != document.id)
        {
            self.notify("textDocument/didClose", json!({"textDocument":{"uri":uri}}))?;
            docs.remove(&uri);
        }
        if let Some(previous) = docs.get(&uri) {
            ensure!(
                document.id != previous.id || document.version >= previous.version,
                "Obsolete document request"
            );
            if previous.id == document.id
                && document.text == previous.text
                && document.version == previous.version
            {
                return Ok(());
            }
            let change = if self.0.incremental.load(Ordering::Acquire) {
                let (line, character) = utf16_position(&previous.text, previous.text.len())?;
                json!({"range":{"start":{"line":0,"character":0},"end":{"line":line,"character":character}},"text":document.text.as_ref()})
            } else {
                json!({"text":document.text.as_ref()})
            };
            self.notify("textDocument/didChange", json!({"textDocument":{"uri":uri,"version":document.version.0},"contentChanges":[change]}))?;
        } else {
            self.notify("textDocument/didOpen", json!({"textDocument":{"uri":uri,"languageId":language_id(&document.path),"version":document.version.0,"text":document.text.as_ref()}}))?;
        }
        self.0.shared.diagnostics.lock().unwrap().remove(&uri);
        docs.insert(uri, document.clone());
        self.invalidate(&document.path, document.id, document.version);
        Ok(())
    }
    pub fn close_except(&self, paths: &[std::path::PathBuf]) {
        self.0
            .shared
            .latest_versions
            .lock()
            .unwrap()
            .retain(|path, _| paths.contains(path));
        let mut docs = self.0.shared.documents.lock().unwrap();
        docs.retain(|uri, doc| {
            if paths.contains(&doc.path) {
                return true;
            }
            let _ = self.notify("textDocument/didClose", json!({"textDocument":{"uri":uri}}));
            self.0.shared.diagnostics.lock().unwrap().remove(uri);
            false
        });
    }
    pub fn did_save(&self, document: &DocumentSnapshot) -> Result<()> {
        self.sync(document)?;
        self.notify(
            "textDocument/didSave",
            json!({"textDocument":{"uri":file_uri(&document.path)?},"text":document.text.as_ref()}),
        )
    }
    pub fn diagnostics(&self) -> HashMap<String, Value> {
        self.0.shared.diagnostics.lock().unwrap().clone()
    }
    pub fn completion(&self, document: DocumentSnapshot, offset: usize) -> Result<Value> {
        let (line, character) = utf16_position(&document.text, offset)?;
        let value = self.document_request(
            &document,
            "textDocument/completion",
            json!({"position":{"line":line,"character":character},"context":{"triggerKind":1}}),
        )?;
        Ok(if value.is_null() { json!([]) } else { value })
    }
    pub fn document_request(
        &self,
        document: &DocumentSnapshot,
        method: &str,
        mut params: Value,
    ) -> Result<Value> {
        self.sync(document)?;
        params["textDocument"] = json!({"uri":file_uri(&document.path)?});
        self.request_guarded(method, params, Some(document))
    }
    pub fn notify(&self, method: &str, params: Value) -> Result<()> {
        send(
            &self.0.shared,
            &json!({"jsonrpc":"2.0","method":method,"params":params}),
        )
    }
    pub fn request(&self, method: &str, params: Value) -> Result<Value> {
        self.request_guarded(method, params, None)
    }
    fn request_guarded(
        &self,
        method: &str,
        params: Value,
        document: Option<&DocumentSnapshot>,
    ) -> Result<Value> {
        ensure!(self.is_alive(), "Language server is not running");
        let id = self.0.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::channel();
        self.0.shared.pending.lock().unwrap().insert(id, sender);
        let result = (|| {
            send(
                &self.0.shared,
                &json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
            )?;
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                if let Some(doc) = document {
                    ensure!(self.current_version(doc), "Obsolete document revision");
                    let docs = self.0.shared.documents.lock().unwrap();
                    ensure!(
                        docs.get(&file_uri(&doc.path)?).is_some_and(
                            |current| current.id == doc.id && current.version == doc.version
                        ),
                        "Obsolete language response"
                    );
                }
                ensure!(self.is_alive(), "Language server stopped");
                ensure!(Instant::now() < deadline, "LSP request timed out: {method}");
                match receiver.recv_timeout(Duration::from_millis(25)) {
                    Ok(Ok(mut value)) => {
                        if let Some(doc) = document {
                            ensure!(self.current_version(doc), "Obsolete document revision");
                            ensure!(
                                self.0
                                    .shared
                                    .documents
                                    .lock()
                                    .unwrap()
                                    .get(&file_uri(&doc.path)?)
                                    .is_some_and(|current| current.id == doc.id
                                        && current.version == doc.version),
                                "Obsolete language response"
                            );
                        }
                        if self.0.phpactor_compat.load(Ordering::Acquire) {
                            normalize_phpactor_closed_versions(
                                &mut value,
                                &self.0.shared.documents.lock().unwrap(),
                            );
                        }
                        return Ok(value);
                    }
                    Ok(Err(error)) => bail!("{error}"),
                    Err(mpsc::RecvTimeoutError::Disconnected) => bail!("Server disconnected"),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        })();
        self.0.shared.pending.lock().unwrap().remove(&id);
        if result.is_err() {
            let _ = self.notify("$/cancelRequest", json!({"id":id}));
        }
        result
    }
}
// Phpactor represents unopened disk files with version 0 instead of JSON null.
// Never weaken version validation for any URI that the client has opened.
fn normalize_phpactor_closed_versions(
    value: &mut Value,
    documents: &HashMap<String, DocumentSnapshot>,
) {
    match value {
        Value::Array(values) => {
            for value in values {
                normalize_phpactor_closed_versions(value, documents);
            }
        }
        Value::Object(object) => {
            if let Some(document) = object.get_mut("textDocument")
                && document["version"] == 0
                && document["uri"]
                    .as_str()
                    .is_some_and(|uri| !documents.contains_key(uri))
            {
                document["version"] = Value::Null;
            }
            for value in object.values_mut() {
                normalize_phpactor_closed_versions(value, documents);
            }
        }
        _ => {}
    }
}

fn send(shared: &Shared, value: &Value) -> Result<()> {
    shared
        .input
        .try_send(serde_json::to_vec(value)?)
        .context("LSP write queue is full or closed")
}
fn read_loop(mut reader: impl BufRead, shared: &Shared) -> Result<()> {
    while let Some(value) = read_message(&mut reader)? {
        if let Some(method) = value.get("method").and_then(Value::as_str) {
            if let Some(id) = value.get("id") {
                let response = match method {
                    "workspace/configuration" => {
                        json!({"jsonrpc":"2.0","id":id,"result":value.pointer("/params/items").and_then(Value::as_array).map(|items|vec![Value::Null;items.len()]).unwrap_or_default()})
                    }
                    "window/workDoneProgress/create"
                    | "client/registerCapability"
                    | "client/unregisterCapability" => {
                        json!({"jsonrpc":"2.0","id":id,"result":null})
                    }
                    "workspace/applyEdit" => {
                        if let Some(edits) = shared.captured_edits.lock().unwrap().as_mut()
                            && edits.len() < 2
                        {
                            edits.push(value["params"]["edit"].clone());
                        }
                        json!({"jsonrpc":"2.0","id":id,"result":{"applied":false,"failureReason":"Captured for user preview; no changes applied yet"}})
                    }
                    _ => {
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unsupported client request"}})
                    }
                };
                send(shared, &response)?;
            } else if method == "textDocument/publishDiagnostics" {
                let params = &value["params"];
                if let Some(uri) = params["uri"].as_str() {
                    let docs = shared.documents.lock().unwrap();
                    if let Some(doc) = docs.get(uri)
                        && params["version"]
                            .as_u64()
                            .is_none_or(|v| v == doc.version.0)
                    {
                        let mut params = params.clone();
                        params["version"] = json!(doc.version.0);
                        shared
                            .diagnostics
                            .lock()
                            .unwrap()
                            .insert(uri.to_string(), params);
                    }
                }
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
pub fn file_uri(path: &Path) -> Result<String> {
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
        // A detected tool triggers Phpactor's auto-configuration prompt. An unsupported
        // prompt used to silently create .phpactor.json with the integration disabled.
        std::fs::write(
            root.join("composer.json"),
            r#"{"require-dev":{"phpstan/phpstan":"*"}}"#,
        )?;
        std::fs::write(
            root.join("composer.lock"),
            r#"{"packages":[],"packages-dev":[{"name":"phpstan/phpstan","version":"2.0.0"}]}"#,
        )?;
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
        assert!(
            !root.join(".phpactor.json").exists(),
            "Starting Phpactor must not create configuration in the user's project"
        );
        Ok(())
    }
}
