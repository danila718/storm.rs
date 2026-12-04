use super::*;
use std::{path::PathBuf, sync::Arc, time::Duration};
use storm_editor::Document;
use storm_project::{SavedDocument, Session};

pub(super) struct Tab {
    pub document: Entity<Document>,
    pub group: usize,
    pub external: Option<External>,
    pub missing: bool,
    pub _subscriptions: Vec<Subscription>,
}
#[derive(Clone)]
pub(super) enum External {
    Modified(Arc<str>),
    Deleted,
    Unreadable(String),
}

impl Workspace {
    pub(super) fn session(&self, cx: &App) -> Option<Session> {
        let root = self.project.as_ref()?.root.clone();
        if self.restoring || self.recovery_error {
            return None;
        }
        Some(Session {
            schema: 2,
            root: root.clone(),
            documents: self
                .tabs
                .iter()
                .map(|tab| {
                    let doc = tab.document.read(cx);
                    let dirty = tab.missing || doc.dirty(cx);
                    SavedDocument {
                        path: doc.path.strip_prefix(&root).unwrap().to_path_buf(),
                        group: tab.group,
                        cursor: doc.cursor(cx),
                        draft: dirty.then(|| doc.snapshot(cx).text.to_string()),
                        baseline: dirty.then(|| doc.baseline().to_string()),
                    }
                })
                .collect(),
            active: self.active.each_ref().map(|doc| {
                doc.as_ref()
                    .map(|doc| doc.read(cx).path.strip_prefix(&root).unwrap().to_path_buf())
            }),
            active_group: self.active_group,
            split: self.split,
            split_sizes: self.split_sizes,
            panels: Some(self.settings.panels()),
        })
    }
    pub(super) fn schedule_checkpoint(&mut self, cx: &mut Context<Self>) {
        if self.restoring || self.closing {
            return;
        }
        self.session_revision += 1;
        self.recovery_task = Some(cx.spawn(async move |owner, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let _ = owner.update(cx, |this, cx| this.checkpoint(cx));
        }));
    }
    pub(super) fn checkpoint(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session(cx) else {
            return;
        };
        self.session_revision += 1;
        let revision = self.session_revision;
        let receipt = self.session_writer.save(session);
        cx.spawn(async move |owner, cx| {
            let result = receipt.recv().await;
            let _ = owner.update(cx, |this, cx| {
                if revision != this.session_revision {
                    return;
                }
                if !matches!(result, Ok(Ok(()))) {
                    this.status = format!("Recovery was not saved: {result:?}").into();
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(super) fn switch_project(
        &mut self,
        project: ProjectContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving || self.restoring || self.closing || self.git_mutating {
            return;
        }
        if self
            .project
            .as_ref()
            .is_some_and(|current| current.root == project.root)
        {
            self.scan_disk(window, cx);
            self.status = "Project is already open".into();
            return;
        }
        let receipt = self
            .session(cx)
            .map(|session| self.session_writer.save(session));
        self.recovery_task = None;
        self.restoring = true;
        for tab in &self.tabs {
            tab.document
                .read(cx)
                .buffer
                .clone()
                .update(cx, |state, cx| state.set_readonly(true, cx));
        }
        self.status = "Saving the current workspace before switching…".into();
        cx.spawn_in(window, async move |owner, cx| {
            let result = if let Some(receipt) = receipt {
                receipt
                    .recv()
                    .await
                    .unwrap_or_else(|_| Err("Recovery writer stopped".into()))
            } else {
                Ok(())
            };
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    if let Err(error) = result {
                        this.restoring = false;
                        for tab in &this.tabs {
                            tab.document
                                .read(cx)
                                .buffer
                                .clone()
                                .update(cx, |state, cx| state.set_readonly(false, cx));
                        }
                        this.status = format!("Project switch cancelled: {error}").into();
                        cx.notify();
                        return;
                    }
                    this.generation += 1;
                    this.navigation = Default::default();
                    this.document = None;
                    this.tabs.clear();
                    this.active = [None, None];
                    this.active_group = 0;
                    this.split = false;
                    this.split_sizes = None;
                    this.index = Default::default();
                    this.watcher = None;
                    this.expanded.clear();
                    this.tree_scroll = UniformListScrollHandle::new();
                    this.scanning = false;
                    this.recovery_error = false;
                    this.search_cancel
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    this.search_task = None;
                    this.search_results = Default::default();
                    this.terminal = None;
                    this.git = None;
                    this.git_preview = None;
                    this.git_changes = None;
                    this.git_preview_open = false;
                    this.git_preview_active = false;
                    this.git_subscription = None;
                    this.lsp = None;
                    this.language_poll = None;
                    this.workspace_undo = None;
                    this.trusted = false;
                    this.starting_tools = false;
                    this.project = Some(project);
                    this.start_project(window, cx);
                    cx.notify();
                })
            });
        })
        .detach();
    }
    pub(super) fn start_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &self.project else {
            return;
        };
        let root = project.root.clone();
        let store = self.session_store.clone();
        let generation = self.generation;
        self.restoring = true;
        self.status = "Opening project and restoring documents…".into();
        let work = cx.background_spawn(async move {
            let watcher = storm_project::ProjectWatcher::new(&root).ok();
            let session = store.load(&root)?;
            let index = storm_project::FileIndex::scan(&root);
            let mut files = Vec::new();
            let mut skipped = 0;
            if let Some(session) = &session {
                for saved in &session.documents {
                    let path = root.join(&saved.path);
                    let disk = storm_project::load_file(&root, &path);
                    match (&saved.draft, disk) {
                        (Some(draft), disk) => {
                            // Validate an existing parent even when the file is absent.
                            if let Some(parent) = path.parent()
                                && parent.exists()
                            {
                                anyhow::ensure!(
                                    parent.canonicalize()?.starts_with(&root),
                                    "Recovery path escapes project"
                                );
                            }
                            let baseline: Arc<str> = saved.baseline.clone().unwrap().into();
                            let (path, external, missing) = match disk {
                                Ok(file) => {
                                    let change = (file.text != baseline)
                                        .then_some(External::Modified(file.text));
                                    (file.path, change, false)
                                }
                                Err(error) => {
                                    let missing = !path.try_exists().unwrap_or(true);
                                    let change = if missing {
                                        External::Deleted
                                    } else {
                                        External::Unreadable(format!("{error:#}"))
                                    };
                                    (path, Some(change), missing)
                                }
                            };
                            files.push((
                                path,
                                Arc::<str>::from(draft.as_str()),
                                Some(baseline),
                                external,
                                missing,
                                saved.clone(),
                            ));
                        }
                        (None, Ok(file)) => {
                            files.push((file.path, file.text, None, None, false, saved.clone()))
                        }
                        (None, Err(_)) => skipped += 1,
                    }
                }
            }
            Ok::<_, anyhow::Error>((watcher, session, index, files, skipped))
        });
        cx.spawn_in(window, async move |owner, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    if generation != this.generation {
                        return;
                    }
                    match result {
                        Ok((watcher, session, index, files, skipped)) => {
                            this.watcher = watcher;
                            this.index = Arc::new(index);
                            for (path, text, baseline, external, missing, saved) in files {
                                let doc = this.add_document(path, text, saved.group, window, cx);
                                doc.update(cx, |doc, cx| {
                                    if let Some(baseline) = baseline {
                                        doc.restore_baseline(baseline);
                                    }
                                    doc.jump(saved.cursor, window, cx);
                                });
                                let tab = this.tabs.last_mut().unwrap();
                                tab.external = external;
                                tab.missing = missing;
                            }
                            if let Some(session) = session {
                                if let Some(panels) = &session.panels {
                                    this.settings.apply_panels(panels);
                                }
                                this.split = session.split;
                                this.split_sizes = session.split_sizes;
                                this.active_group = session.active_group;
                                for (group, path) in session.active.iter().enumerate() {
                                    if let Some(path) = path {
                                        this.active[group] = this.tabs.iter()
                                            .find(|tab| tab.group == group && tab.document.read(cx).path == session.root.join(path))
                                            .map(|tab| tab.document.clone());
                                    }
                                }
                            }
                            this.restoring = false;
                            this.document = this.active[this.active_group].clone();
                            this.reveal_active_file(cx);
                            if let Some(doc) = &this.document {
                                doc.update(cx, |doc, cx| doc.focus(window, cx));
                            }
                            this.status = format!(
                                "Project ready · {} tabs restored · {skipped} unavailable files skipped{}",
                                this.tabs.len(),
                                if this.watcher.is_none() { " · polling disk changes" } else { "" }
                            ).into();
                            this.checkpoint(cx);
                            this.watch_project(window, cx);
                        }
                        Err(error) => {
                            this.restoring = false;
                            this.recovery_error = true;
                            this.status = format!("Recovery preserved; cannot restore: {error:#}").into();
                        }
                    }
                    cx.notify();
                })
            });
        }).detach();
    }

    fn watch_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.generation;
        cx.spawn_in(window, async move |owner, cx| {
            let mut ticks = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                ticks += 1;
                let result = cx.update(|window, cx| {
                    owner.update(cx, |this, cx| {
                        if this.generation != generation {
                            return false;
                        }
                        let event = this
                            .watcher
                            .as_ref()
                            .is_some_and(|watcher| watcher.events.try_recv().is_ok());
                        if event || ticks % 10 == 0 {
                            this.scan_disk(window, cx);
                        }
                        true
                    })
                });
                if !matches!(result, Ok(Ok(true))) {
                    break;
                }
            }
        })
        .detach();
    }
    pub(super) fn scan_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scanning || self.saving || self.restoring || self.closing || self.git_mutating {
            return;
        }
        let Some(project) = &self.project else {
            return;
        };
        self.scanning = true;
        self.disk_revision += 1;
        let disk_revision = self.disk_revision;
        let generation = self.generation;
        let root = project.root.clone();
        let snapshots: Vec<_> = self
            .tabs
            .iter()
            .map(|tab| {
                (
                    tab.document.clone(),
                    tab.document.read(cx).snapshot(cx),
                    tab.document.read(cx).baseline(),
                )
            })
            .collect();
        let reads: Vec<_> = snapshots
            .iter()
            .map(|(_, snapshot, _)| snapshot.path.clone())
            .collect();
        let work = cx.background_spawn(async move {
            let index = storm_project::FileIndex::scan(&root);
            let files: Vec<_> = reads
                .iter()
                .map(|path| {
                    storm_project::load_file(&root, path)
                        .map(|file| file.text)
                        .map_err(|error| {
                            if !path.try_exists().unwrap_or(true) {
                                External::Deleted
                            } else {
                                External::Unreadable(format!("{error:#}"))
                            }
                        })
                })
                .collect();
            (index, files)
        });
        cx.spawn_in(window, async move |owner, cx| {
            let (index, files) = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    if this.generation != generation || this.disk_revision != disk_revision {
                        return;
                    }
                    this.scanning = false;
                    if this.git_mutating {
                        return;
                    }
                    this.index = Arc::new(index);
                    for ((document, snapshot, baseline), disk) in snapshots.into_iter().zip(files) {
                        let Some(tab) = this.tabs.iter_mut().find(|t| t.document == document)
                        else {
                            continue;
                        };
                        let current = document.read(cx);
                        if current.path != snapshot.path
                            || current.baseline() != baseline
                            || current.version.load(std::sync::atomic::Ordering::SeqCst)
                                != snapshot.version.0
                            || this.saving
                        {
                            continue;
                        }
                        match disk {
                            Ok(text) if text == current.baseline() => {
                                tab.external = None;
                                tab.missing = false;
                            }
                            Ok(text) if !current.dirty(cx) && !tab.missing => {
                                document.update(cx, |doc, cx| doc.reload(text, window, cx));
                                tab.external = None;
                            }
                            Ok(text) => {
                                tab.external = Some(External::Modified(text));
                                tab.missing = false;
                            }
                            Err(External::Deleted) if tab.missing && tab.external.is_none() => {}
                            Err(error) => {
                                tab.missing = matches!(error, External::Deleted);
                                tab.external = Some(error);
                            }
                        }
                    }
                    this.schedule_checkpoint(cx);
                    if this.search_mode {
                        this.run_search(window, cx);
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }
    pub(super) fn add_document(
        &mut self,
        path: PathBuf,
        text: Arc<str>,
        group: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Document> {
        let document = cx.new(|cx| Document::new(path, text, window, cx));
        let changed = cx.subscribe_in(
            &document,
            window,
            |this, document, _: &storm_editor::Changed, window, cx| {
                this.navigation.invalidate();
                if let Some(hub) = &this.lsp {
                    let doc = document.read(cx);
                    for server in &hub.servers {
                        server.client.invalidate(
                            &doc.path,
                            doc.id,
                            storm_core::DocumentVersion(
                                doc.version.load(std::sync::atomic::Ordering::SeqCst),
                            ),
                        );
                    }
                }
                this.schedule_checkpoint(cx);
                if this.search_mode {
                    this.run_search(window, cx);
                }
                cx.notify();
            },
        );
        let focused = cx.subscribe(
            &document,
            |this, document, _: &storm_editor::Focused, cx| {
                if this.document.as_ref() != Some(&document) {
                    this.navigation.invalidate();
                }
                if let Some(tab) = this.tabs.iter().find(|t| t.document == document) {
                    if tab.group == 0 {
                        this.git_preview_active = false;
                    }
                    this.active_group = tab.group;
                    this.active[tab.group] = Some(document.clone());
                    this.document = Some(document);
                    this.schedule_checkpoint(cx);
                    cx.notify();
                }
            },
        );
        let navigate = cx.subscribe_in(
            &document,
            window,
            |this, document, event: &storm_editor::Navigate, window, cx| {
                this.activate(document.clone(), None, window, cx);
                this.request_navigation(
                    document.clone(),
                    event.offset,
                    super::navigation::Kind::Smart,
                    window,
                    cx,
                );
            },
        );
        self.tabs.push(Tab {
            document: document.clone(),
            group,
            external: None,
            missing: false,
            _subscriptions: vec![changed, focused, navigate],
        });
        self.active[group] = Some(document.clone());
        self.attach_completion(cx);
        document
    }
    pub(super) fn activate(
        &mut self,
        document: Entity<Document>,
        position: Option<(u32, u32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigation.invalidate();
        if let Some(tab) = self.tabs.iter().find(|t| t.document == document) {
            if tab.group == 0 {
                self.git_preview_active = false;
            }
            self.active_group = tab.group;
            self.active[tab.group] = Some(document.clone());
            self.document = Some(document.clone());
            self.reveal_active_file(cx);
            document.update(cx, |doc, cx| {
                if let Some(position) = position {
                    doc.jump(position, window, cx);
                } else {
                    doc.focus(window, cx);
                }
            });
            self.schedule_checkpoint(cx);
            cx.notify();
        }
    }
    pub(super) fn open_path(
        &mut self,
        path: PathBuf,
        position: Option<(u32, u32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.restoring || self.closing || self.recovery_error || self.git_mutating {
            return;
        }
        if let Some(tab) = self.tabs.iter().find(|t| t.document.read(cx).path == path) {
            self.activate(tab.document.clone(), position, window, cx);
            return;
        }
        let Some(project) = &self.project else {
            return;
        };
        let root = project.root.clone();
        let generation = self.generation;
        let work = cx.background_spawn(async move { storm_project::load_file(&root, &path) });
        cx.spawn_in(window, async move |owner, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    if generation != this.generation || this.closing || this.git_mutating {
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
                            } else {
                                if this.tabs.len() >= 256 {
                                    this.status =
                                        "Close a tab before opening another (limit 256).".into();
                                    cx.notify();
                                    return;
                                }
                                this.add_document(
                                    file.path,
                                    file.text,
                                    this.active_group,
                                    window,
                                    cx,
                                )
                            };
                            this.activate(document, position, window, cx);
                        }
                        Err(error) => {
                            this.status = format!("Cannot open file: {error:#}").into();
                            cx.notify();
                        }
                    }
                })
            });
        })
        .detach();
    }
    pub(super) fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let docs = self
            .tabs
            .iter()
            .filter(|t| t.missing || t.document.read(cx).dirty(cx))
            .map(|t| t.document.clone())
            .collect();
        self.save_documents(docs, window, cx);
    }
    pub(super) fn save_documents(
        &mut self,
        documents: Vec<Entity<Document>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving || self.closing || self.git_mutating {
            return;
        }
        let Some(project) = &self.project else {
            return;
        };
        let root = project.root.clone();
        let mut jobs = Vec::new();
        for document in documents {
            let Some(tab) = self.tabs.iter().find(|t| t.document == document) else {
                continue;
            };
            if tab.external.is_some() {
                self.status =
                    "Resolve the external change before saving (Use disk / Keep mine).".into();
                cx.notify();
                return;
            }
            let doc = document.read(cx);
            jobs.push((
                document.clone(),
                doc.snapshot(cx),
                doc.baseline(),
                tab.missing,
            ));
        }
        if jobs.is_empty() {
            return;
        }
        self.saving = true;
        self.status = "Saving…".into();
        cx.notify();
        let requests: Vec<_> = jobs
            .iter()
            .map(|(_, snapshot, baseline, missing)| (snapshot.clone(), baseline.clone(), *missing))
            .collect();
        let work = cx.background_spawn(async move {
            requests
                .into_iter()
                .map(|(snapshot, baseline, missing)| {
                    let result = if missing {
                        storm_project::create_file(
                            &root,
                            snapshot.path.strip_prefix(&root).unwrap(),
                            &snapshot.text,
                        )
                        .map(|_| ())
                    } else {
                        storm_project::save_file(&snapshot.path, &baseline, &snapshot.text)
                    };
                    result.map_err(|error| format!("{}: {error:#}", snapshot.path.display()))
                })
                .collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |owner, cx| {
            let results = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    this.saving = false;
                    let mut errors = Vec::new();
                    for ((document, snapshot, _, _), result) in jobs.into_iter().zip(results) {
                        match result {
                            Ok(()) => {
                                document.update(cx, |doc, cx| doc.saved(&snapshot, cx));
                                if let Some(hub) = &this.lsp {
                                    let hub = hub.clone();
                                    let saved = snapshot.clone();
                                    cx.background_spawn(async move { hub.save(&saved) })
                                        .detach();
                                }
                                if let Some(tab) =
                                    this.tabs.iter_mut().find(|t| t.document == document)
                                {
                                    tab.missing = false;
                                    tab.external = None;
                                }
                            }
                            Err(error) => errors.push(error),
                        }
                    }
                    this.status = if errors.is_empty() {
                        "Saved".into()
                    } else {
                        format!("Not saved: {}", errors.join("; ")).into()
                    };
                    this.checkpoint(cx);
                    this.scan_disk(window, cx);
                    if let Some(git) = &this.git {
                        git.update(cx, |git, cx| git.refresh(window, cx));
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }
    pub(super) fn resolve_external(
        &mut self,
        document: Entity<Document>,
        use_disk: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving || self.restoring || self.closing || self.git_mutating {
            return;
        }
        let Some(tab) = self.tabs.iter_mut().find(|t| t.document == document) else {
            return;
        };
        match tab.external.clone() {
            Some(External::Modified(text)) => {
                document.update(cx, |doc, cx| {
                    if use_disk {
                        doc.reload(text, window, cx);
                    } else {
                        doc.accept_disk(text, cx);
                    }
                });
                tab.external = None;
            }
            Some(External::Deleted) if !use_disk => {
                tab.external = None;
                self.status =
                    "File missing · Cmd+S recreates it without overwriting an existing file."
                        .into();
            }
            _ => return,
        }
        self.schedule_checkpoint(cx);
        cx.notify();
    }
    pub(super) fn move_to_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.document.clone() else {
            return;
        };
        let old = self.active_group;
        let new = 1 - old;
        let tab = self
            .tabs
            .iter_mut()
            .find(|t| t.document == document)
            .unwrap();
        tab.group = new;
        self.active[old] = self
            .tabs
            .iter()
            .rev()
            .find(|t| t.group == old)
            .map(|t| t.document.clone());
        self.split = true;
        self.activate(document, None, window, cx);
    }
    pub(super) fn merge_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Move the existing entities: buffers, subscriptions and undo history stay intact.
        let current = self
            .document
            .clone()
            .filter(|doc| self.tabs.iter().any(|tab| &tab.document == doc))
            .or_else(|| self.active[0].clone())
            .or_else(|| self.active[1].clone());
        self.tabs.sort_by_key(|tab| tab.group);
        for tab in &mut self.tabs {
            tab.group = 0;
        }
        self.active_group = 0;
        self.active = [current.clone(), None];
        self.document = if self.git_preview_active {
            None
        } else {
            current
        };
        self.split = false;
        self.split_sizes = None;
        if let Some(doc) = &self.document {
            doc.update(cx, |doc, cx| doc.focus(window, cx));
        }
        self.status = "Single editor · all tabs kept".into();
        self.checkpoint(cx);
        cx.notify();
    }
    fn remove_tab(
        &mut self,
        document: &Entity<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigation.invalidate();
        self.tabs.retain(|t| t.document != *document);
        for group in 0..2 {
            if self.active[group].as_ref() == Some(document) {
                self.active[group] = self
                    .tabs
                    .iter()
                    .rev()
                    .find(|t| t.group == group)
                    .map(|t| t.document.clone());
            }
        }
        self.document = if self.git_preview_active && self.active_group == 0 {
            None
        } else {
            self.active[self.active_group].clone()
        };
        if self.split
            && (self.tabs.iter().all(|t| t.group == 0) || self.tabs.iter().all(|t| t.group == 1))
        {
            self.merge_editors(window, cx);
            return;
        }
        if let Some(doc) = &self.document {
            doc.update(cx, |doc, cx| doc.focus(window, cx));
        }
        self.checkpoint(cx);
        cx.notify();
    }
    pub(super) fn close_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.git_preview_active && self.active_group == 0 {
            self.close_git_preview(window, cx);
            return;
        }
        let Some(document) = self.document.clone() else {
            return;
        };
        self.close_document(document, window, cx);
    }
    pub(super) fn close_document(
        &mut self,
        document: Entity<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving
            || self.git_mutating
            || self.restoring
            || self.closing
            || !self.tabs.iter().any(|tab| tab.document == document)
        {
            return;
        }
        if !document.read(cx).dirty(cx)
            && !self
                .tabs
                .iter()
                .any(|t| t.document == document && t.missing)
        {
            self.remove_tab(&document, window, cx);
            return;
        }
        let prompt = window.prompt(
            PromptLevel::Warning,
            &format!("Close unsaved {}?", document.read(cx).path.file_name().unwrap_or_default().to_string_lossy()),
            Some("Save keeps this tab open until the write completes. Discard removes this draft from recovery."),
            &["Cancel", "Save", "Discard"],
            cx,
        );
        let generation = self.generation;
        cx.spawn_in(window, async move |owner, cx| {
            let answer = prompt.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    if this.saving
                        || this.git_mutating
                        || this.restoring
                        || this.closing
                        || this.generation != generation
                        || !this.tabs.iter().any(|tab| tab.document == document)
                    {
                        return;
                    }
                    match answer {
                        Ok(1) => this.save_documents(vec![document], window, cx),
                        Ok(2) => this.remove_tab(&document, window, cx),
                        _ => {}
                    }
                })
            });
        })
        .detach();
    }
}
