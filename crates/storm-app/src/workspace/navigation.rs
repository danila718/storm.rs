use super::*;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use storm_core::DocumentSnapshot;
use storm_editor::Document;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Location {
    path: PathBuf,
    position: (u32, u32),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Smart,
    Definition,
    References,
}
#[derive(Default)]
pub(super) struct Navigation {
    revision: u64,
    task: Option<Task<()>>,
    history: History,
}
impl Navigation {
    pub fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.task = None;
    }
    pub fn can_back(&self) -> bool {
        !self.history.back.is_empty()
    }
    pub fn can_forward(&self) -> bool {
        !self.history.forward.is_empty()
    }
}
#[derive(Default)]
struct History {
    back: Vec<Location>,
    forward: Vec<Location>,
}
#[derive(Clone)]
enum Movement {
    Jump(Location),
    Back(Location),
    Forward(Location),
}
impl History {
    fn push(stack: &mut Vec<Location>, location: Location) {
        if stack.last() != Some(&location) {
            stack.push(location);
        }
        if stack.len() > 200 {
            stack.remove(0);
        }
    }
    fn commit(&mut self, movement: Movement, target: &Location) {
        match movement {
            Movement::Jump(origin) if &origin != target => {
                Self::push(&mut self.back, origin);
                self.forward.clear();
            }
            Movement::Back(current) if self.back.last() == Some(target) => {
                self.back.pop();
                Self::push(&mut self.forward, current);
            }
            Movement::Forward(current) if self.forward.last() == Some(target) => {
                self.forward.pop();
                Self::push(&mut self.back, current);
            }
            _ => {}
        }
    }
}
#[derive(Clone)]
struct Row {
    location: Location,
    label: String,
}

impl ProjectWorkspace {
    pub(super) fn navigation_command(
        &mut self,
        command: CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            command,
            CommandId::NavigateBack | CommandId::NavigateForward
        ) {
            let Some(current) = self.navigation_location(cx) else {
                return;
            };
            let (target, movement) = if command == CommandId::NavigateBack {
                (
                    self.navigation.history.back.last().cloned(),
                    Movement::Back(current),
                )
            } else {
                (
                    self.navigation.history.forward.last().cloned(),
                    Movement::Forward(current),
                )
            };
            if let Some(target) = target {
                self.open_navigation(target, movement, window, cx);
            }
        } else if let Some(document) = self.document.clone() {
            let doc = document.read(cx);
            let snapshot = doc.snapshot(cx);
            let position = doc.cursor(cx);
            if let Ok(offset) = storm_lsp::byte_offset(&snapshot.text, position.0, position.1) {
                let kind = if command == CommandId::FindReferences {
                    Kind::References
                } else {
                    Kind::Definition
                };
                self.request_navigation(document, offset, kind, window, cx);
            }
        }
    }
    fn navigation_location(&self, cx: &App) -> Option<Location> {
        let doc = self.document.as_ref()?.read(cx);
        Some(Location {
            path: doc.path.clone(),
            position: doc.cursor(cx),
        })
    }
    pub(super) fn request_navigation(
        &mut self,
        document: Entity<Document>,
        offset: usize,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.restoring || self.closing || self.git_mutating {
            return;
        }
        let Some(hub) = self.lsp.clone().filter(|hub| hub.is_alive()) else {
            self.status = "Trust the project and start language servers to navigate code".into();
            cx.notify();
            return;
        };
        let Some(root) = self.project.as_ref().map(|p| p.root.clone()) else {
            return;
        };
        let snapshot = document.read(cx).snapshot(cx);
        let expected_cursor = document.read(cx).cursor(cx);
        let snapshots: Vec<_> = self
            .tabs
            .iter()
            .map(|t| t.document.read(cx).snapshot(cx))
            .collect();
        self.navigation.invalidate();
        let revision = self.navigation.revision;
        let generation = self.generation;
        self.status = "Finding code locations…".into();
        cx.notify();
        let requested = snapshot.clone();
        let open_buffers = snapshots.clone();
        let work = cx.background_spawn(async move {
            let symbols = storm_editor::navigation_symbols(&requested.path, &requested.text);
            let symbol = symbols.iter().find(|s| s.range.contains(&offset));
            if kind == Kind::Smart && symbol.is_none() {
                return Ok::<_, anyhow::Error>((
                    vec![],
                    "No navigable symbol here".to_string(),
                    None,
                ));
            }
            let references = kind == Kind::References
                || kind == Kind::Smart && symbol.is_some_and(|s| s.declaration);
            let name = symbol
                .and_then(|s| requested.text.get(s.range.clone()))
                .unwrap_or("symbol");
            let position = storm_lsp::utf16_position(&requested.text, offset)?;
            let origin = Location {
                path: requested.path.clone(),
                position,
            };
            let method = if references {
                "textDocument/references"
            } else {
                "textDocument/definition"
            };
            // All unsaved buffers must reach the server before cross-file resolution.
            hub.sync(&open_buffers);
            let mut params = json!({"position": {"line": position.0, "character": position.1}});
            if references {
                params["context"] = json!({"includeDeclaration": false});
            }
            let responses = hub.request(&requested, method, params);
            let mut locations = Vec::new();
            for response in responses {
                collect_locations(&response.value, &mut locations);
            }
            if references {
                locations.retain(|loc| {
                    !(loc.path == requested.path
                        && symbol.is_some_and(|s| {
                            s.declaration
                                && storm_lsp::byte_offset(
                                    &requested.text,
                                    loc.position.0,
                                    loc.position.1,
                                )
                                .is_ok_and(|offset| s.range.contains(&offset))
                        }))
                });
            }
            let title = format!(
                "{} · {name}",
                if references { "Usages" } else { "Definitions" }
            );
            let rows = location_rows(locations, &root, &open_buffers);
            Ok((rows, title, Some((origin, references))))
        });
        self.navigation.task = Some(cx.spawn_in(window, async move |owner, cx| {
            let result = work.await;
            let _ = owner.update_in(cx, |this, window, cx| {
                if this.generation != generation
                    || this.navigation.revision != revision
                    || this.document.as_ref() != Some(&document)
                    || document.read(cx).cursor(cx) != expected_cursor
                    || !this.navigation_snapshots_current(&snapshots, cx)
                {
                    return;
                }
                match result {
                    Ok((rows, title, Some((origin, references)))) if !rows.is_empty() => {
                        this.status = if rows.len() == 1000 {
                            "Showing up to 1000 locations".into()
                        } else {
                            format!("{} locations", rows.len()).into()
                        };
                        if !references && rows.len() == 1 {
                            this.open_navigation(
                                rows[0].location.clone(),
                                Movement::Jump(origin),
                                window,
                                cx,
                            );
                        } else {
                            this.navigation_popup(
                                title, rows, origin, snapshots, revision, window, cx,
                            );
                        }
                    }
                    Ok((_, title, _)) => this.status = format!("{title} · no results").into(),
                    Err(error) => this.status = format!("Navigation failed: {error:#}").into(),
                }
                cx.notify();
            });
        }));
    }
    fn navigation_snapshots_current(&self, snapshots: &[DocumentSnapshot], cx: &App) -> bool {
        snapshots.iter().all(|s| {
            self.tabs.iter().any(|tab| {
                let doc = tab.document.read(cx);
                doc.id == s.id && doc.path == s.path && doc.snapshot(cx).version == s.version
            })
        })
    }
    #[allow(clippy::too_many_arguments)]
    fn navigation_popup(
        &self,
        title: String,
        rows: Vec<Row>,
        origin: Location,
        snapshots: Vec<DocumentSnapshot>,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = std::sync::Arc::new(rows);
        let owner = cx.entity().downgrade();
        let generation = self.generation;
        let state = cx.new(|cx| CommandState::new(window, cx));
        window.open_dialog(cx, move |dialog, _, _| {
            let (rows, owner, state, origin, snapshots) = (
                rows.clone(),
                owner.clone(),
                state.clone(),
                origin.clone(),
                snapshots.clone(),
            );
            dialog.title(title.clone()).content(move |content, _, _| {
                let (selected, owner, origin, snapshots) = (
                    rows.clone(),
                    owner.clone(),
                    origin.clone(),
                    snapshots.clone(),
                );
                content.child(
                    Command::new(&state)
                        .large()
                        .bordered(false)
                        .placeholder("Filter by file or code…")
                        .items(
                            rows.iter()
                                .map(|r| CommandItem::new().label(r.label.clone())),
                        )
                        .on_confirm(move |index, window, cx| {
                            let Some(row) = selected.get(index.row).cloned() else {
                                return;
                            };
                            window.close_dialog(cx);
                            let _ = owner.update(cx, |this, cx| {
                                if this.generation != generation
                                    || this.navigation.revision != revision
                                    || !this.navigation_snapshots_current(&snapshots, cx)
                                {
                                    return;
                                }
                                this.open_navigation(
                                    row.location,
                                    Movement::Jump(origin.clone()),
                                    window,
                                    cx,
                                );
                            });
                        }),
                )
            })
        });
    }

    fn open_navigation(
        &mut self,
        target: Location,
        movement: Movement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.restoring || self.closing || self.git_mutating || self.recovery_error {
            return;
        }
        self.navigation.invalidate();
        if let Some(document) = self
            .tabs
            .iter()
            .find(|t| t.document.read(cx).path == target.path)
            .map(|t| t.document.clone())
        {
            self.finish_navigation(document, target, movement, window, cx);
            return;
        }
        let Some(root) = self.project.as_ref().map(|p| p.root.clone()) else {
            return;
        };
        let revision = self.navigation.revision;
        let generation = self.generation;
        let expected_origin = self.navigation_location(cx);
        let path = target.path.clone();
        let work = cx.background_spawn(async move { storm_project::load_file(&root, &path) });
        self.navigation.task = Some(cx.spawn_in(window, async move |owner, cx| {
            let result = work.await;
            let _ = owner.update_in(cx, |this, window, cx| {
                if this.generation != generation
                    || this.navigation.revision != revision
                    || this.navigation_location(cx) != expected_origin
                    || this.closing
                    || this.git_mutating
                {
                    return;
                }
                match result {
                    Ok(file) => {
                        let document = if let Some(tab) = this
                            .tabs
                            .iter()
                            .find(|t| t.document.read(cx).path == file.path)
                        {
                            tab.document.clone()
                        } else if this.tabs.len() < 256 {
                            this.add_document(file.path, file.text, this.active_group, window, cx)
                        } else {
                            this.status = "Close a tab before navigating (limit 256)".into();
                            cx.notify();
                            return;
                        };
                        this.finish_navigation(document, target, movement, window, cx);
                    }
                    Err(error) => {
                        this.status = format!("Cannot open navigation target: {error:#}").into();
                        cx.notify();
                    }
                }
            });
        }));
    }
    fn finish_navigation(
        &mut self,
        document: Entity<Document>,
        target: Location,
        movement: Movement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigation.history.commit(movement, &target);
        self.activate(document, Some(target.position), window, cx);
        self.status = format!(
            "{}:{}:{}",
            target
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy(),
            target.position.0 + 1,
            target.position.1 + 1
        )
        .into();
        cx.notify();
    }
}

fn collect_locations(value: &Value, out: &mut Vec<Location>) {
    if let Some(array) = value.as_array() {
        for value in array {
            collect_locations(value, out);
        }
        return;
    }
    let Some(uri) = value
        .get("targetUri")
        .or_else(|| value.get("uri"))
        .and_then(Value::as_str)
    else {
        return;
    };
    let Some(path) = url::Url::parse(uri)
        .ok()
        .and_then(|u| u.to_file_path().ok())
    else {
        return;
    };
    let Some(range) = value
        .get("targetSelectionRange")
        .or_else(|| value.get("range"))
    else {
        return;
    };
    let Some(line) = range["start"]["line"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
    else {
        return;
    };
    let Some(character) = range["start"]["character"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
    else {
        return;
    };
    out.push(Location {
        path,
        position: (line, character),
    });
}
fn location_rows(
    locations: Vec<Location>,
    root: &Path,
    snapshots: &[DocumentSnapshot],
) -> Vec<Row> {
    let mut sources = BTreeMap::new();
    let mut rows = BTreeMap::new();
    for mut location in locations {
        let Ok(path) = location.path.canonicalize() else {
            continue;
        };
        if !path.starts_with(root) {
            continue;
        }
        location.path = path;
        let source = sources.entry(location.path.clone()).or_insert_with(|| {
            snapshots
                .iter()
                .find(|s| s.path == location.path)
                .map(|s| s.text.clone())
                .or_else(|| {
                    storm_project::load_file(root, &location.path)
                        .ok()
                        .map(|f| f.text)
                })
        });
        let Some(source) = source else {
            continue;
        };
        if storm_lsp::byte_offset(source, location.position.0, location.position.1).is_err() {
            continue;
        }
        let snippet: String = source
            .lines()
            .nth(location.position.0 as usize)
            .unwrap_or_default()
            .trim()
            .chars()
            .take(160)
            .collect();
        let label = format!(
            "{}:{}:{}  {snippet}",
            location
                .path
                .strip_prefix(root)
                .unwrap_or(&location.path)
                .display(),
            location.position.0 + 1,
            location.position.1 + 1
        );
        rows.entry(location.clone())
            .or_insert(Row { location, label });
        if rows.len() >= 1000 {
            break;
        }
    }
    rows.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::{History, Location, Movement, collect_locations, location_rows};
    use serde_json::json;
    use storm_core::DocumentSnapshot;
    fn loc(line: u32) -> Location {
        Location {
            path: "test.php".into(),
            position: (line, 0),
        }
    }
    #[test]
    fn history_tracks_actual_caret_and_discards_forward_branch() {
        let mut history = History::default();
        history.commit(Movement::Jump(loc(1)), &loc(10));
        history.commit(Movement::Back(loc(12)), &loc(1));
        assert!(history.back.is_empty());
        assert_eq!(history.forward, vec![loc(12)]);
        history.commit(Movement::Forward(loc(2)), &loc(12));
        assert_eq!(history.back, vec![loc(2)]);
        history.commit(Movement::Back(loc(12)), &loc(2));
        history.commit(Movement::Jump(loc(2)), &loc(30));
        assert!(history.forward.is_empty());
        for line in 0..250 {
            history.commit(Movement::Jump(loc(line)), &loc(300));
        }
        assert_eq!(history.back.len(), 200);
    }
    #[test]
    fn locations_accept_links_and_locations_but_reject_invalid_positions() {
        let mut locations = vec![];
        collect_locations(
            &json!([
                {"uri":"file:///tmp/a.php","range":{"start":{"line":1,"character":2}}},
                {"targetUri":"file:///tmp/b.php","targetRange":{"start":{"line":0,"character":0}},"targetSelectionRange":{"start":{"line":3,"character":4}}},
                {"uri":"https://example.com","range":{"start":{"line":1,"character":2}}},
                {"uri":"file:///tmp/a.php","range":{"start":{"line":-1,"character":2}}}
            ]),
            &mut locations,
        );
        assert_eq!(locations.len(), 2);
        assert_eq!(locations[1].position, (3, 4));
    }
    #[test]
    fn rows_deduplicate_and_show_unsaved_unicode_snippets() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = root.join("call.php");
        std::fs::write(&path, "old\n").unwrap();
        let snapshot = DocumentSnapshot {
            id: storm_core::DocumentId(1),
            version: storm_core::DocumentVersion(2),
            path: path.clone(),
            text: "/* 😀 */ $mail->send();\n".into(),
        };
        let location = Location {
            path,
            position: (0, 16),
        };
        let rows = location_rows(vec![location.clone(), location], &root, &[snapshot]);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].label.contains("😀"));
        assert!(rows[0].label.contains("send()"));
    }
}
