use super::*;
use crate::git_view::{GitEvent, GitView, Request};
use documents::External;

impl ProjectWorkspace {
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
            GitEvent::Run(request) => cx.emit(ProjectEvent::GitRequest(git, request.clone())),
        }
    }
    pub(super) fn show_git_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.git_preview.is_none() || self.closing || self.restoring {
            return;
        }
        self.git_preview_open = true;
        self.git_preview_active = true;
        self.active_group = 0;
        self.document = None;
        if self.visible {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }
    pub(super) fn close_git_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.git_preview_open = false;
        let active = self.git_preview_active && self.active_group == 0;
        self.git_preview_active = false;
        if active {
            if self.visible {
                self.focus.focus(window, cx);
            }
            self.document = self.active[0].clone();
            if let Some(document) = self.document.clone() {
                self.activate(document, None, window, cx);
            }
        }
        cx.notify();
    }
    pub(crate) fn git_dirty(
        &self,
        request: &Request,
        cx: &App,
    ) -> Vec<Entity<storm_editor::Document>> {
        self.tabs
            .iter()
            .filter(|tab| {
                let doc = tab.document.read(cx);
                doc.path.starts_with(&request.repository.root)
                    && request
                        .operation
                        .affects_buffer(&request.repository.root, &doc.path)
                    && (doc.dirty(cx) || tab.missing)
            })
            .map(|t| t.document.clone())
            .collect()
    }
    pub(crate) fn git_ready(&self) -> bool {
        !self.git_mutating
            && !self.saving
            && !self.restoring
            && !self.closing
            && !self.recovery_error
    }
    pub(crate) fn save_git_documents(
        &mut self,
        documents: Vec<Entity<storm_editor::Document>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_documents(documents, window, cx);
    }
    pub(crate) fn prepare_git(
        &mut self,
        changes_worktree: bool,
        cx: &mut Context<Self>,
    ) -> Vec<GitBuffer> {
        self.git_mutating = true;
        self.disk_revision += 1;
        self.scanning = false;
        let snapshots = if changes_worktree {
            self.tabs
                .iter()
                .map(|t| GitBuffer {
                    document: t.document.clone(),
                    snapshot: t.document.read(cx).snapshot(cx),
                    baseline: t.document.read(cx).baseline(),
                })
                .collect()
        } else {
            Vec::new()
        };
        for buffer in &snapshots {
            buffer
                .document
                .read(cx)
                .buffer
                .clone()
                .update(cx, |s, cx| s.set_readonly(true, cx));
        }
        self.status = "Git operation in this worktree…".into();
        cx.notify();
        snapshots
    }
    pub(crate) fn finish_git(
        &mut self,
        snapshots: Vec<GitBuffer>,
        files: Vec<Result<std::sync::Arc<str>, External>>,
        success: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.git_mutating = false;
        for (buffer, disk) in snapshots.into_iter().zip(files) {
            let GitBuffer {
                document,
                snapshot,
                baseline,
            } = buffer;
            let Some(tab) = self.tabs.iter_mut().find(|t| t.document == document) else {
                continue;
            };
            let current = document.read(cx);
            if current.path == snapshot.path
                && current.baseline() == baseline
                && current.version.load(std::sync::atomic::Ordering::SeqCst) == snapshot.version.0
            {
                match disk {
                    Ok(text) if text == baseline => {
                        tab.external = None;
                        tab.missing = false;
                    }
                    Ok(text) if !current.dirty(cx) => {
                        document.update(cx, |d, cx| d.reload(text, window, cx));
                        tab.external = None;
                        tab.missing = false;
                    }
                    Ok(text) => tab.external = Some(External::Modified(text)),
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
                .update(cx, |s, cx| s.set_readonly(false, cx));
        }
        self.status = if success {
            "Git operation completed"
        } else {
            "Git operation failed · see Git panel"
        }
        .into();
        self.checkpoint(cx);
        self.scan_disk(window, cx);
        if self.visible
            && let Some(git) = &self.git
        {
            git.update(cx, |g, cx| g.refresh(window, cx));
        }
        cx.notify();
    }
}

pub(crate) struct GitBuffer {
    pub document: Entity<storm_editor::Document>,
    pub snapshot: storm_core::DocumentSnapshot,
    pub baseline: std::sync::Arc<str>,
}
