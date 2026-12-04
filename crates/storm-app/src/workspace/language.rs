use super::*;
use component::{
    dialog::{DialogAction, DialogClose, DialogFooter},
    input::{Editor, EditorState, Input, InputState},
};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use storm_core::DocumentSnapshot;

#[derive(Clone)]
struct ResultRow {
    label: String,
    path: Option<PathBuf>,
    position: (u32, u32),
    action: Option<storm_lsp::Response>,
}
impl ProjectWorkspace {
    pub(super) fn stop_language_servers(&mut self, cx: &mut Context<Self>) {
        self.navigation.invalidate();
        self.language_poll = None;
        self.language_generation += 1;
        self.starting_tools = false;
        if let Some(hub) = self.lsp.take() {
            for server in hub.servers {
                server.client.stop();
            }
        }
        for tab in &self.tabs {
            tab.document
                .read(cx)
                .buffer
                .clone()
                .update(cx, |state, cx| {
                    state.lsp_mut().completion_provider = None;
                    state.lsp_mut().hover_provider = None;
                    if let Some(set) = state.diagnostics_mut() {
                        set.clear();
                    }
                    cx.notify();
                });
        }
        self.status = "Language servers stopped".into();
        cx.notify();
    }

    pub(super) fn poll_language(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        self.language_poll = Some(cx.spawn(async move |owner, cx| {
            let mut last_status = String::new();
            loop {
                let Ok(Some((hub, docs))) = owner.update(cx, |this, cx| {
                    if this.generation != generation {
                        return None;
                    }
                    let hub = this.lsp.clone()?;
                    let status = hub.summary();
                    if status != last_status {
                        last_status = status;
                        if this.visible {
                            cx.notify();
                        }
                    }
                    let docs: Vec<_> = this
                        .tabs
                        .iter()
                        .map(|t| t.document.read(cx).snapshot(cx))
                        .collect();
                    for (tab, snapshot) in this.tabs.iter().zip(&docs).filter(|_| this.visible) {
                        let diagnostics = hub
                            .diagnostics(snapshot)
                            .into_iter()
                            .filter_map(|v| serde_json::from_value::<lsp_types::Diagnostic>(v).ok())
                            .map(component::highlighter::Diagnostic::from)
                            .collect::<Vec<_>>();
                        tab.document
                            .read(cx)
                            .buffer
                            .clone()
                            .update(cx, |state, cx| {
                                if let Some(set) = state.diagnostics_mut() {
                                    if set
                                        .iter()
                                        .map(|entry| &entry.diagnostic)
                                        .eq(diagnostics.iter())
                                    {
                                        return;
                                    }
                                    set.clear();
                                    set.extend(diagnostics);
                                    cx.notify();
                                }
                            });
                    }
                    Some((hub, docs))
                }) else {
                    break;
                };
                cx.background_spawn(async move { hub.sync(&docs) }).await;
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
            }
        }));
    }
    pub(super) fn language_command(
        &mut self,
        command: CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if command == CommandId::UndoWorkspaceEdit {
            if let Some(plan) = self.workspace_undo.clone() {
                self.apply_workspace_edit(plan, true, window, cx);
            } else {
                self.status = "No workspace edit to undo".into();
                cx.notify();
            }
            return;
        }
        if command == CommandId::ShowProblems {
            let rows = self
                .tabs
                .iter()
                .flat_map(|tab| {
                    let snapshot = tab.document.read(cx).snapshot(cx);
                    self.lsp
                        .as_ref()
                        .map(|hub| hub.diagnostics(&snapshot))
                        .unwrap_or_default()
                        .into_iter()
                        .map(move |d| ResultRow {
                            label: format!(
                                "{}:{} · {} · {}",
                                snapshot
                                    .path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy(),
                                d["range"]["start"]["line"].as_u64().unwrap_or(0) + 1,
                                d["source"].as_str().unwrap_or("LSP"),
                                d["message"].as_str().unwrap_or_default()
                            ),
                            path: Some(snapshot.path.clone()),
                            position: position(&d["range"]["start"]),
                            action: None,
                        })
                })
                .collect();
            self.show_language_results("Diagnostics", rows, None, window, cx);
            return;
        }
        let Some(document) = self.document.clone() else {
            return;
        };
        let snapshot = document.read(cx).snapshot(cx);
        let cursor = document.read(cx).cursor(cx);
        if self.lsp.is_none() {
            self.status = "Trust the project and start language servers first".into();
            cx.notify();
            return;
        }
        if matches!(
            command,
            CommandId::RenameSymbol | CommandId::WorkspaceSymbols
        ) {
            let input = cx.new(|cx| {
                InputState::new(window, cx).placeholder(if command == CommandId::RenameSymbol {
                    "New symbol name"
                } else {
                    "Symbol name"
                })
            });
            let owner = cx.entity().downgrade();
            let generation = self.generation;
            let ui_epoch = self.ui_epoch;
            window.open_dialog(cx, move |dialog, _, _| {
                let owner = owner.clone();
                let input = input.clone();
                let query = input.clone();
                let snapshot = snapshot.clone();
                dialog
                    .title(command.label())
                    .footer(
                        DialogFooter::new()
                            .child(
                                DialogClose::new()
                                    .child(Button::new("cancel-language").label("Cancel")),
                            )
                            .child(DialogAction::new().child(
                                Button::new("request-language").primary().label(
                                    if command == CommandId::RenameSymbol {
                                        "Preview rename"
                                    } else {
                                        "Search"
                                    },
                                ),
                            )),
                    )
                    .content(move |content, _, _| content.child(Input::new(&input)))
                    .on_ok(move |_, window, cx| {
                        let text = query.read(cx).value().to_string();
                        if text.trim().is_empty() {
                            return false;
                        }
                        let _ = owner.update(cx, |this, cx| {
                            if this.generation == generation
                                && this.ui_epoch == ui_epoch
                                && this.visible
                                && !this.closing
                            {
                                this.request_language(
                                    command,
                                    snapshot.clone(),
                                    cursor,
                                    Some(text),
                                    window,
                                    cx,
                                );
                            }
                        });
                        true
                    })
            });
        } else {
            self.request_language(command, snapshot, cursor, None, window, cx);
        }
    }
    fn request_language(
        &mut self,
        command: CommandId,
        snapshot: DocumentSnapshot,
        cursor: (u32, u32),
        argument: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hub) = self.lsp.clone() else { return };
        let position = json!({"line":cursor.0,"character":cursor.1});
        let mut params = json!({"position":position});
        let method = match command {
            CommandId::SignatureHelp => "textDocument/signatureHelp",
            CommandId::DocumentSymbols => "textDocument/documentSymbol",
            CommandId::WorkspaceSymbols => {
                params = json!({"query":argument.unwrap_or_default()});
                "workspace/symbol"
            }
            CommandId::RenameSymbol => {
                params["newName"] = json!(argument.unwrap_or_default());
                "textDocument/rename"
            }
            CommandId::CodeActions => {
                params["range"] = json!({"start":position,"end":position});
                params["context"] = json!({"diagnostics":hub.diagnostics(&snapshot)});
                "textDocument/codeAction"
            }
            _ => return,
        };
        self.status = format!("{}…", command.label().trim_end_matches('…')).into();
        cx.notify();
        let generation = self.generation;
        let ui_epoch = self.ui_epoch;
        let open_versions: Vec<_> = self
            .tabs
            .iter()
            .map(|t| t.document.read(cx).snapshot(cx))
            .collect();
        let requested = snapshot.clone();
        let work = cx.background_spawn(async move { hub.request(&requested, method, params) });
        cx.spawn_in(window, async move |owner, cx| {
            let responses = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    if this.generation != generation
                        || this.ui_epoch != ui_epoch
                        || !this.visible
                        || this.closing
                        || !this.snapshot_current(&snapshot, cx)
                        || !open_versions.iter().all(|s| this.snapshot_current(s, cx))
                    {
                        return;
                    }
                    if command == CommandId::RenameSymbol {
                        if let Some(response) = responses.into_iter().find(|r| !r.value.is_null()) {
                            this.preview_workspace_edit(response.value, window, cx);
                        } else {
                            this.status =
                                "No rename returned for this symbol (see server logs)".into();
                            cx.notify();
                        }
                        return;
                    }
                    let mut rows = Vec::new();
                    for response in responses {
                        match command {
                            CommandId::CodeActions => {
                                for action in response.value.as_array().into_iter().flatten() {
                                    rows.push(ResultRow {
                                        label: format!(
                                            "{} · {}",
                                            response.server,
                                            action["title"].as_str().unwrap_or("Code action")
                                        ),
                                        path: None,
                                        position: (0, 0),
                                        action: Some(storm_lsp::Response {
                                            server: response.server.clone(),
                                            value: action.clone(),
                                        }),
                                    });
                                }
                            }
                            CommandId::SignatureHelp => {
                                for signature in response.value["signatures"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                {
                                    rows.push(ResultRow {
                                        label: format!(
                                            "{} · {}",
                                            response.server,
                                            signature["label"].as_str().unwrap_or_default()
                                        ),
                                        path: None,
                                        position: (0, 0),
                                        action: None,
                                    });
                                }
                            }
                            _ => collect_locations(
                                &response.value,
                                &response.server,
                                &snapshot.path,
                                &mut rows,
                            ),
                        }
                    }
                    this.status = format!("{} results", rows.len()).into();
                    cx.notify();
                    this.show_language_results(command.label(), rows, Some(snapshot), window, cx);
                })
            });
        })
        .detach();
    }
    fn snapshot_current(&self, snapshot: &DocumentSnapshot, cx: &App) -> bool {
        self.tabs.iter().any(|t| {
            let doc = t.document.read(cx);
            doc.id == snapshot.id && doc.snapshot(cx).version == snapshot.version
        })
    }
    fn show_language_results(
        &mut self,
        title: &str,
        rows: Vec<ResultRow>,
        snapshot: Option<DocumentSnapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = title.to_string();
        let rows = Arc::new(rows);
        let owner = cx.entity().downgrade();
        let generation = self.generation;
        let ui_epoch = self.ui_epoch;
        let state = cx.new(|cx| CommandState::new(window, cx));
        window.open_dialog(cx, move |dialog, _, _| {
            let owner = owner.clone();
            let rows = rows.clone();
            let state = state.clone();
            let snapshot = snapshot.clone();
            dialog.title(title.clone()).content(move |content, _, _| {
                let selected = rows.clone();
                let owner = owner.clone();
                let snapshot = snapshot.clone();
                content.child(
                    Command::new(&state)
                        .large()
                        .bordered(false)
                        .placeholder("Filter results…")
                        .items(
                            rows.iter()
                                .map(|row| CommandItem::new().label(row.label.clone())),
                        )
                        .on_confirm(move |index, window, cx| {
                            if let Some(row) = selected.get(index.row).cloned() {
                                window.close_dialog(cx);
                                let _ = owner.update(cx, |this, cx| {
                                    if this.generation != generation
                                        || this.ui_epoch != ui_epoch
                                        || !this.visible
                                        || this.closing
                                    {
                                        return;
                                    }
                                    if let Some(action) = row.action {
                                        if let Some(snapshot) = snapshot.clone() {
                                            this.resolve_code_action(action, snapshot, window, cx);
                                        }
                                    } else if let Some(path) = row.path {
                                        this.open_path(path, Some(row.position), window, cx);
                                    }
                                });
                            }
                        }),
                )
            })
        });
    }
    fn resolve_code_action(
        &mut self,
        action: storm_lsp::Response,
        snapshot: DocumentSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.snapshot_current(&snapshot, cx) {
            self.status = "Document changed; request code actions again".into();
            cx.notify();
            return;
        }
        if action.value.get("disabled").is_some() {
            self.status = action.value["disabled"]["reason"]
                .as_str()
                .unwrap_or("Action disabled")
                .to_string()
                .into();
            cx.notify();
            return;
        }
        if let Some(edit) = action.value.get("edit") {
            self.preview_workspace_edit(edit.clone(), window, cx);
            return;
        }
        if action.value["command"]["command"] == "transform"
            && let Some(server) = self
                .lsp
                .as_ref()
                .and_then(|h| h.servers.iter().find(|s| s.name == action.server))
                .cloned()
        {
            let command = action.value["command"].clone();
            let generation = self.generation;
            let ui_epoch = self.ui_epoch;
            let versions: Vec<_> = self
                .tabs
                .iter()
                .map(|t| t.document.read(cx).snapshot(cx))
                .collect();
            let work = cx.background_spawn(async move { server.client.command_edit(command) });
            cx.spawn_in(window, async move |owner, cx| {
                let result = work.await;
                let _ = cx.update(|window, cx| {
                    owner.update(cx, |this, cx| {
                        if this.generation != generation
                            || this.ui_epoch != ui_epoch
                            || !this.visible
                            || this.closing
                            || !versions.iter().all(|s| this.snapshot_current(s, cx))
                        {
                            return;
                        }
                        match result {
                            Ok(edit) => this.preview_workspace_edit(edit, window, cx),
                            Err(error) => {
                                this.status = format!("Cannot preview action: {error:#}").into();
                                cx.notify();
                            }
                        }
                    })
                });
            })
            .detach();
            return;
        }
        if action.value.get("data").is_some()
            && let Some(server) = self
                .lsp
                .as_ref()
                .and_then(|h| h.servers.iter().find(|s| s.name == action.server))
                .cloned()
        {
            let work = cx.background_spawn(async move {
                server.client.request("codeAction/resolve", action.value)
            });
            let generation = self.generation;
            let ui_epoch = self.ui_epoch;
            cx.spawn_in(window, async move |owner, cx| {
                let result = work.await;
                let _ = cx.update(|window, cx| {
                    owner.update(cx, |this, cx| {
                        if this.generation != generation
                            || this.ui_epoch != ui_epoch
                            || !this.visible
                            || this.closing
                            || !this.snapshot_current(&snapshot, cx)
                        {
                            return;
                        }
                        match result {
                            Ok(value) if value.get("edit").is_some() => {
                                this.preview_workspace_edit(value["edit"].clone(), window, cx)
                            }
                            other => {
                                this.status =
                                    format!("Cannot preview this action: {other:?}").into();
                                cx.notify();
                            }
                        }
                    })
                });
            })
            .detach();
        } else {
            self.status =
                "This action requires a server command; only previewable text edits are supported"
                    .into();
            cx.notify();
        }
    }
    fn preview_workspace_edit(&mut self, edit: Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &self.project else { return };
        let root = project.root.clone();
        let generation = self.generation;
        let ui_epoch = self.ui_epoch;
        let buffers: std::collections::BTreeMap<_, _> = self
            .tabs
            .iter()
            .map(|t| {
                let s = t.document.read(cx).snapshot(cx);
                (s.path, (s.text, Some(s.version.0)))
            })
            .collect();
        let work = cx.background_spawn(async move {
            storm_lsp::prepare_edit(&root, &edit, |path| {
                if let Some(value) = buffers.get(path) {
                    Ok(value.clone())
                } else {
                    let file = storm_project::load_file(&root, path)?;
                    Ok((file.text, None))
                }
            })
        });
        cx.spawn_in(window, async move |owner, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    if this.generation != generation
                        || this.ui_epoch != ui_epoch
                        || !this.visible
                        || this.closing
                    {
                        return;
                    }
                    match result {
                        Ok(plan) => {
                            let mut text = String::new();
                            for file in &plan.files {
                                text.push_str(&format!(
                                    "--- {} (before)\n+++ {} (after)\n",
                                    file.path.display(),
                                    file.path.display()
                                ));
                                for line in file.before.lines() {
                                    text.push_str(&format!("- {line}\n"));
                                }
                                for line in file.after.lines() {
                                    text.push_str(&format!("+ {line}\n"));
                                }
                                text.push('\n');
                            }
                            let preview = cx.new(|cx| {
                                let mut state = EditorState::new(window, cx)
                                    .language("plain")
                                    .default_value(text);
                                state.set_readonly(true, cx);
                                state
                            });
                            let owner = cx.entity().downgrade();
                            let plan = Arc::new(plan);
                            window.open_dialog(cx, move |dialog, _, _| {
                                let preview = preview.clone();
                                let owner = owner.clone();
                                let plan = plan.clone();
                                dialog
                                    .title(format!(
                                        "Preview · {} files · apply to buffers",
                                        plan.files.len()
                                    ))
                                    .w(px(850.))
                                    .footer(
                                        DialogFooter::new()
                                            .child(
                                                DialogClose::new().child(
                                                    Button::new("cancel-edit").label("Cancel"),
                                                ),
                                            )
                                            .child(
                                                DialogAction::new().child(
                                                    Button::new("apply-edit")
                                                        .primary()
                                                        .label("Apply changes"),
                                                ),
                                            ),
                                    )
                                    .content(move |content, _, _| {
                                        content.child(div().h(px(420.)).child(
                                            Editor::new(&preview).size_full().font_family("Menlo"),
                                        ))
                                    })
                                    .on_ok(move |_, window, cx| {
                                        let _ = owner.update(cx, |this, cx| {
                                            if this.generation == generation
                                                && this.ui_epoch == ui_epoch
                                                && this.visible
                                                && !this.closing
                                            {
                                                this.apply_workspace_edit(
                                                    (*plan).clone(),
                                                    false,
                                                    window,
                                                    cx,
                                                )
                                            }
                                        });
                                        true
                                    })
                            });
                        }
                        Err(error) => {
                            this.status = format!("Cannot prepare changes: {error:#}").into();
                            cx.notify();
                        }
                    }
                })
            });
        })
        .detach();
    }
    fn apply_workspace_edit(
        &mut self,
        plan: storm_lsp::EditPlan,
        undo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.git_mutating {
            self.status = "Wait for the Git operation to finish".into();
            cx.notify();
            return;
        }
        if self.saving || self.restoring || self.closing {
            return;
        }
        // Preflight every buffer before the first mutation. No partial application.
        for file in &plan.files {
            let expected = if undo { &file.after } else { &file.before };
            if let Some(tab) = self
                .tabs
                .iter()
                .find(|t| t.document.read(cx).path == file.path)
            {
                let current = tab.document.read(cx).snapshot(cx);
                if current.text != *expected
                    || (!undo && file.version.is_some_and(|v| v != current.version.0))
                    || tab.external.is_some()
                {
                    self.status="Changes were not applied: a target document changed. Request a new preview.".into();
                    cx.notify();
                    return;
                }
            } else if undo || file.version.is_some() {
                self.status = "Changes were not applied: a target tab was closed".into();
                cx.notify();
                return;
            }
        }
        if self.tabs.len()
            + plan
                .files
                .iter()
                .filter(|f| !self.tabs.iter().any(|t| t.document.read(cx).path == f.path))
                .count()
            > 256
        {
            self.status = "Close tabs before applying this edit".into();
            cx.notify();
            return;
        }
        // Read closed files off the UI thread, then revalidate open buffers at commit.
        let closed: Vec<_> = plan
            .files
            .iter()
            .filter(|f| !self.tabs.iter().any(|t| t.document.read(cx).path == f.path))
            .cloned()
            .collect();
        if !closed.is_empty() {
            let generation = self.generation;
            let root = self.project.as_ref().unwrap().root.clone();
            let work = cx.background_spawn(async move {
                closed
                    .iter()
                    .map(|f| {
                        let loaded = storm_project::load_file(&root, &f.path)?;
                        anyhow::ensure!(loaded.text == f.before, "File changed on disk");
                        Ok(loaded)
                    })
                    .collect::<anyhow::Result<Vec<_>>>()
            });
            cx.spawn_in(window, async move |owner, cx| {
                let result = work.await;
                let _ = cx.update(|window, cx| {
                    owner.update(cx, |this, cx| {
                        if this.generation != generation || this.closing {
                            return;
                        }
                        match result {
                            Ok(files) => {
                                let active = this.active.clone();
                                let document = this.document.clone();
                                for file in files {
                                    if !this
                                        .tabs
                                        .iter()
                                        .any(|t| t.document.read(cx).path == file.path)
                                    {
                                        this.add_document(
                                            file.path,
                                            file.text,
                                            this.active_group,
                                            window,
                                            cx,
                                        );
                                    }
                                }
                                this.active = active;
                                this.document = document;
                                this.apply_workspace_edit(plan, undo, window, cx);
                            }
                            Err(error) => {
                                this.status = format!("Changes were not applied: {error:#}").into();
                                cx.notify();
                            }
                        }
                    })
                });
            })
            .detach();
            return;
        }
        for file in &plan.files {
            let document = self
                .tabs
                .iter()
                .find(|t| t.document.read(cx).path == file.path)
                .unwrap()
                .document
                .clone();
            let text = if undo {
                file.before.clone()
            } else {
                file.after.clone()
            };
            document.update(cx, |doc, cx| {
                let baseline = doc.baseline();
                doc.reload(text, window, cx);
                doc.restore_baseline(baseline);
            });
        }
        self.workspace_undo = if undo { None } else { Some(plan) };
        self.status = if undo {
            "Workspace edit undone · save to write files"
        } else {
            "Changes applied to buffers · Cmd+Alt+Z undoes the operation · Cmd+Alt+S saves"
        }
        .into();
        self.schedule_checkpoint(cx);
        cx.notify();
    }
}
fn position(value: &Value) -> (u32, u32) {
    (
        value["line"].as_u64().unwrap_or(0) as u32,
        value["character"].as_u64().unwrap_or(0) as u32,
    )
}
fn collect_locations(
    value: &Value,
    server: &str,
    current: &std::path::Path,
    rows: &mut Vec<ResultRow>,
) {
    if let Some(values) = value.as_array() {
        for value in values {
            collect_locations(value, server, current, rows);
        }
        return;
    }
    if value.is_null() {
        return;
    }
    let location = value.get("location").unwrap_or(value);
    let uri = location["uri"]
        .as_str()
        .or_else(|| location["targetUri"].as_str());
    let path = uri
        .and_then(|uri| url::Url::parse(uri).ok()?.to_file_path().ok())
        .or_else(|| value.get("name").map(|_| current.to_path_buf()));
    let range = location
        .get("targetSelectionRange")
        .or_else(|| location.get("selectionRange"))
        .or_else(|| location.get("range"));
    if let (Some(path), Some(range)) = (path, range) {
        let pos = position(&range["start"]);
        rows.push(ResultRow {
            label: format!(
                "{} · {} · {}:{}",
                server,
                value["name"].as_str().unwrap_or("Location"),
                path.file_name().unwrap_or_default().to_string_lossy(),
                pos.0 + 1
            ),
            path: Some(path),
            position: pos,
            action: None,
        });
    }
    if let Some(children) = value.get("children") {
        collect_locations(children, server, current, rows);
    }
}
