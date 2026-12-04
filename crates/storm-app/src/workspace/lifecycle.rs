use super::*;
use crate::git_view::{GitView, Request};
use std::path::Path;

pub(crate) enum ProjectEvent {
    Dirty,
    GitRequest(Entity<GitView>, Box<Request>),
}
impl EventEmitter<ProjectEvent> for ProjectWorkspace {}
impl ProjectWorkspace {
    pub(crate) fn root(&self) -> &Path {
        &self.project.as_ref().unwrap().root
    }
    pub(crate) fn dirty(&self, cx: &App) -> bool {
        self.tabs
            .iter()
            .any(|t| t.missing || t.document.read(cx).dirty(cx))
    }
    pub(crate) fn dirty_names(&self, cx: &App) -> Vec<String> {
        self.tabs
            .iter()
            .filter(|t| t.missing || t.document.read(cx).dirty(cx))
            .map(|t| {
                t.document
                    .read(cx)
                    .path
                    .strip_prefix(self.root())
                    .unwrap()
                    .display()
                    .to_string()
            })
            .collect()
    }
    pub(super) fn report_dirty(&mut self, cx: &mut Context<Self>) {
        let dirty = self.dirty(cx);
        if dirty != self.reported_dirty {
            self.reported_dirty = dirty;
            cx.emit(ProjectEvent::Dirty);
        }
    }
    pub(crate) fn busy_reason(&self) -> Option<&'static str> {
        if self.restoring {
            Some("restoring documents")
        } else if self.saving {
            Some("saving files")
        } else if self.git_mutating {
            Some("running Git")
        } else if self.starting_tools {
            Some("starting language servers")
        } else {
            None
        }
    }
    pub(crate) fn terminal_names(&self, cx: &App) -> Vec<String> {
        self.terminal
            .as_ref()
            .map(|t| t.read(cx).running_names(cx))
            .unwrap_or_default()
    }
    pub(crate) fn apply_settings(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        let panels = self.settings.panels();
        self.settings = settings.clone();
        self.settings.apply_panels(&panels);
        if self.visible {
            cx.notify();
        }
    }
    pub(crate) fn set_visible(
        &mut self,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.visible == visible {
            return;
        }
        self.ui_epoch += 1;
        self.navigation.invalidate();
        if !visible {
            self.saved_focus = window.focused(cx);
        }
        self.visible = visible;
        if let Some(git) = &self.git {
            git.update(cx, |g, cx| g.set_visible(visible, window, cx));
        }
        if let Some(terminal) = &self.terminal {
            terminal.update(cx, |t, cx| t.set_visible(visible, cx));
        }
        if visible {
            if let Some(focus) = &self.saved_focus {
                focus.focus(window, cx);
            } else if let Some(document) = &self.document {
                document.update(cx, |d, cx| d.focus(window, cx));
            } else {
                self.focus.focus(window, cx);
            }
            self.scan_disk(window, cx);
            cx.notify();
        }
    }
    pub(crate) fn freeze(&mut self, frozen: bool, cx: &mut Context<Self>) {
        self.closing = frozen;
        if let Some(terminal) = &self.terminal {
            terminal.update(cx, |t, cx| t.set_frozen(frozen, cx));
        }
        if frozen {
            self.recovery_task = None;
            self.session_revision += 1;
            self.navigation.invalidate();
            self.ui_epoch += 1;
        }
        for tab in &self.tabs {
            tab.document
                .read(cx)
                .buffer
                .clone()
                .update(cx, |s, cx| s.set_readonly(frozen, cx));
        }
        cx.notify();
    }
    pub(crate) fn save_for_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.closing = false;
        self.save_failed = false;
        self.save_all(window, cx);
        self.freeze(true, cx);
    }
    pub(crate) fn close_save_error(&self, cx: &App) -> Option<String> {
        (self.save_failed || self.dirty(cx))
            .then(|| format!("{}: {}", self.root().display(), self.status))
    }
    pub(crate) fn close_checkpoint(
        &mut self,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<Option<async_channel::Receiver<Result<(), String>>>> {
        anyhow::ensure!(self.busy_reason().is_none(), "Project still busy");
        // A failed restore with no buffers may be closed without overwriting its recovery.
        anyhow::ensure!(
            !self.recovery_error || self.tabs.is_empty(),
            "Resolve recovery error before closing"
        );
        self.freeze(true, cx);
        Ok(self.session(cx).map(|s| self.session_writer.save(s)))
    }
    pub(crate) fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.ui_epoch += 1;
        self.recovery_task = None;
        self.search_cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.search_task = None;
        self.tree_task = None;
        self.watcher = None;
        self.stop_language_servers(cx);
        if let Some(terminal) = self.terminal.take() {
            terminal.update(cx, |t, cx| t.shutdown(cx));
        }
        self.git = None;
        self.git_preview = None;
        self.git_changes = None;
        self.git_subscription = None;
        self.document = None;
        self.active = [None, None];
        self.tabs.clear();
    }
}

#[cfg(test)]
impl ProjectWorkspace {
    pub(crate) fn test_git(&self) -> Option<Entity<GitView>> {
        self.git.clone()
    }
    pub(crate) fn test_terminal(&self) -> Option<Entity<crate::terminal_panel::TerminalPanel>> {
        self.terminal.clone()
    }
    pub(crate) fn test_document(&self, _cx: &App) -> Option<Entity<storm_editor::Document>> {
        self.document.clone()
    }
}
