use super::*;
use crate::git_view::{GitEvent, GitView, Request};
use documents::External;

impl Workspace {
    pub(super) fn git_event(
        &mut self,
        git: Entity<GitView>,
        event: &GitEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            GitEvent::Preview => self.show_git_preview(window, cx),
            GitEvent::Updated => cx.notify(),
            GitEvent::FocusPreview => {
                self.active_group = 0;
                self.document = None;
                cx.notify();
            }
            GitEvent::Open(path) => self.open_path(path.clone(), None, window, cx),
            GitEvent::Run(request) => self.run_git(git, request.clone(), window, cx),
        }
    }
    pub(super) fn show_git_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.git_preview.is_none() || self.closing || self.restoring {
            return;
        }
        if !self.git_preview_open && self.settings.bottom_panel == BottomPanel::Git {
            self.settings.bottom_height = self.settings.bottom_height.min(260);
            self.row_layout.update(cx, |state, cx| {
                state.resize_panel(1, px(f32::from(self.settings.bottom_height)), window, cx);
            });
            self.persist(cx);
        }
        self.git_preview_open = true;
        self.git_preview_active = true;
        self.active_group = 0;
        self.document = None;
        self.focus.focus(window, cx);
        cx.notify();
    }
    pub(super) fn close_git_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.git_preview_open = false;
        let active = self.git_preview_active && self.active_group == 0;
        self.git_preview_active = false;
        if active {
            self.focus.focus(window, cx);
            self.document = self.active[0].clone();
            if let Some(document) = self.document.clone() {
                self.activate(document, None, window, cx);
            }
        }
        cx.notify();
    }
    fn run_git(
        &mut self,
        git: Entity<GitView>,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.git_mutating || self.saving || self.restoring || self.closing || self.recovery_error
        {
            git.update(cx, |git, cx| {
                git.finish(
                    Err("Finish the current operation before running Git".into()),
                    false,
                    window,
                    cx,
                )
            });
            return;
        }
        let dirty: Vec<_> = self
            .tabs
            .iter()
            .filter(|tab| {
                let doc = tab.document.read(cx);
                request
                    .operation
                    .affects_buffer(&request.repository.root, &doc.path)
                    && (doc.dirty(cx) || tab.missing)
            })
            .map(|tab| tab.document.clone())
            .collect();
        if !dirty.is_empty() {
            let prompt=window.prompt(PromptLevel::Warning, "Save files before this Git operation?", Some("Git operates on saved files. Save, review the refreshed changes, then repeat the operation. Cancel keeps your drafts."), &["Cancel", "Save files"],cx);
            self.git_mutating = true;
            let generation = self.generation;
            cx.spawn_in(window,async move |owner,cx| {
                let answer=prompt.await;
                let _=cx.update(|window,cx| owner.update(cx,|this,cx| {
                    this.git_mutating=false;
                    if this.generation!=generation { return; }
                    let save=matches!(answer,Ok(1));
                    this.status="Git operation cancelled; drafts kept".into();
                    git.update(cx,|git,cx|git.finish(Ok(if save {"Git operation paused. After saving, review the refreshed diff and repeat the action."}else{"Git operation cancelled; drafts kept."}.into()),false,window,cx));
                    if save { this.save_documents(dirty,window,cx); }
                    cx.notify();
                }));
            }).detach();
            return;
        }
        self.git_mutating = true;
        // Invalidate reads started before Git changes the working tree.
        self.disk_revision += 1;
        self.scanning = false;
        let changes_worktree = request.operation.changes_worktree();
        let snapshots: Vec<_> = if changes_worktree {
            self.tabs
                .iter()
                .map(|tab| {
                    (
                        tab.document.clone(),
                        tab.document.read(cx).snapshot(cx),
                        tab.document.read(cx).baseline(),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        for (document, _, _) in &snapshots {
            document
                .read(cx)
                .buffer
                .clone()
                .update(cx, |state, cx| state.set_readonly(true, cx));
        }
        let paths: Vec<_> = snapshots
            .iter()
            .map(|(_, snapshot, _)| snapshot.path.clone())
            .collect();
        let root = self.project.as_ref().unwrap().root.clone();
        let committed = matches!(request.operation, storm_git::Operation::Commit(_));
        let generation = self.generation;
        self.status = format!("Git: {}…", request.operation.label()).into();
        cx.notify();
        let work = cx.background_spawn(async move {
            let result = request
                .repository
                .execute(&request.operation, &request.stamp)
                .map_err(|e| format!("{e:#}"));
            // Read even after failure/timeout: hooks or a remote operation may have changed files.
            let files: Vec<_> = paths
                .iter()
                .map(|path| {
                    storm_project::load_file(&root, path)
                        .map(|file| file.text)
                        .map_err(|e| {
                            if !path.try_exists().unwrap_or(true) {
                                External::Deleted
                            } else {
                                External::Unreadable(format!("{e:#}"))
                            }
                        })
                })
                .collect();
            (result, files)
        });
        cx.spawn_in(window, async move |owner, cx| {
            let (result, files) = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    this.git_mutating = false;
                    if this.generation != generation {
                        return;
                    }
                    for ((document, snapshot, baseline), disk) in snapshots.into_iter().zip(files) {
                        let Some(tab) = this.tabs.iter_mut().find(|t| t.document == document)
                        else {
                            continue;
                        };
                        let current = document.read(cx);
                        let unchanged = current.path == snapshot.path
                            && current.baseline() == baseline
                            && current.version.load(std::sync::atomic::Ordering::SeqCst)
                                == snapshot.version.0;
                        if unchanged {
                            match disk {
                                Ok(text) if text == baseline => {
                                    tab.external = None;
                                    tab.missing = false;
                                }
                                Ok(text) if !current.dirty(cx) => {
                                    document.update(cx, |doc, cx| doc.reload(text, window, cx));
                                    tab.external = None;
                                    tab.missing = false;
                                }
                                Ok(text) => {
                                    tab.external = Some(External::Modified(text));
                                }
                                Err(error) => {
                                    tab.missing = matches!(error, External::Deleted);
                                    tab.external = Some(error);
                                }
                            }
                        }
                        document
                            .read(cx)
                            .buffer
                            .clone()
                            .update(cx, |state, cx| state.set_readonly(false, cx));
                    }
                    this.status = if result.is_ok() {
                        "Git operation completed".into()
                    } else {
                        "Git operation failed · see Git panel".into()
                    };
                    git.update(cx, |git, cx| git.finish(result, committed, window, cx));
                    this.checkpoint(cx);
                    this.scan_disk(window, cx);
                    cx.notify();
                })
            });
        })
        .detach();
    }
}
