use super::*;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Waiting,
    Prompt,
    Saving,
    Checkpoint,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    CloseProjects,
    Quit,
    RestartForUpdate,
}

pub(super) struct CloseJob {
    ids: Vec<ProjectId>,
    purpose: Purpose,
    revision: u64,
    phase: Phase,
    pub message: String,
}
impl CloseJob {
    pub fn blocks_switch(&self) -> bool {
        self.phase != Phase::Waiting
    }
    pub fn cancellable(&self) -> bool {
        self.phase == Phase::Waiting
    }
}
impl AppShell {
    pub fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Closing the last tab already persisted the empty manifest. With no projects,
        // a damaged history file must not trap the user on the welcome screen.
        if self.close.is_some() {
            return;
        }
        if self.projects.is_empty() && !self.loading && !self.opening {
            cx.quit();
            return;
        }
        self.request_close(
            self.projects.iter().map(|p| p.id).collect(),
            true,
            window,
            cx,
        );
    }
    pub(super) fn request_close(
        &mut self,
        ids: Vec<ProjectId>,
        quit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_close(
            ids,
            if quit {
                Purpose::Quit
            } else {
                Purpose::CloseProjects
            },
            window,
            cx,
        );
    }
    pub(super) fn request_update_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.updates.backend.snapshot().phase != crate::updater::Phase::Ready {
            self.updates.visible = true;
            cx.notify();
            return;
        }
        self.begin_close(
            self.projects.iter().map(|p| p.id).collect(),
            Purpose::RestartForUpdate,
            window,
            cx,
        );
    }
    fn begin_close(
        &mut self,
        ids: Vec<ProjectId>,
        purpose: Purpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.close.is_some() || self.modal || window.has_active_dialog(cx) {
            return;
        }
        if purpose == Purpose::CloseProjects
            && (ids.is_empty()
                || ids
                    .iter()
                    .any(|id| !self.projects.iter().any(|p| p.id == *id)))
        {
            return;
        }
        self.close_revision += 1;
        let revision = self.close_revision;
        self.close = Some(CloseJob {
            ids,
            purpose,
            revision,
            phase: Phase::Waiting,
            message: "Preparing to close…".into(),
        });
        cx.spawn_in(window, async move |owner, cx| {
            loop {
                let again = cx
                    .update(|window, cx| {
                        owner.update(cx, |this, cx| this.poll_close(revision, window, cx))
                    })
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or(false);
                if !again {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
        })
        .detach();
        cx.notify();
    }
    fn poll_close(&mut self, revision: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(job) = self.close.as_ref().filter(|j| j.revision == revision) else {
            return false;
        };
        if matches!(job.phase, Phase::Prompt | Phase::Checkpoint) {
            return true;
        }
        // Opening/restoring the manifest must settle before Quit takes its project snapshot.
        if self.loading || self.opening {
            return true;
        }
        let quit = job.purpose != Purpose::CloseProjects;
        let updating = job.purpose == Purpose::RestartForUpdate;
        let phase = job.phase;
        let ids = if quit {
            self.projects.iter().map(|p| p.id).collect()
        } else {
            job.ids.clone()
        };
        self.close.as_mut().unwrap().ids = ids.clone();
        let busy: Vec<_> = self
            .projects
            .iter()
            .filter(|p| ids.contains(&p.id))
            .filter_map(|p| {
                p.workspace
                    .read(cx)
                    .busy_reason()
                    .map(|r| format!("{}: {r}", p.root.display()))
            })
            .collect();
        if !busy.is_empty() {
            let message = format!("Waiting to close — {}", busy.join("; "));
            if self.close.as_ref().unwrap().message != message {
                self.close.as_mut().unwrap().message = message;
                cx.notify();
            }
            return true;
        }
        if phase == Phase::Saving {
            if let Some(error) = self
                .projects
                .iter()
                .filter(|p| ids.contains(&p.id))
                .find_map(|p| p.workspace.read(cx).close_save_error(cx))
            {
                self.fail_close(
                    format!("Project remains open; files were not fully saved. {error}"),
                    cx,
                );
            } else {
                self.start_checkpoint(window, cx);
            }
            return true;
        }
        let mut dirty = vec![];
        let mut terminals = vec![];
        for tab in self.projects.iter().filter(|p| ids.contains(&p.id)) {
            let workspace = tab.workspace.read(cx);
            dirty.extend(
                workspace
                    .dirty_names(cx)
                    .into_iter()
                    .map(|name| format!("{} / {name}", tab.root.display())),
            );
            terminals.extend(
                workspace
                    .terminal_names(cx)
                    .into_iter()
                    .map(|name| format!("{} — {name}", tab.root.display())),
            );
        }
        if dirty.is_empty() && terminals.is_empty() {
            self.start_checkpoint(window, cx);
            return true;
        }
        let has_drafts = !dirty.is_empty();
        let mut detail = String::new();
        if has_drafts {
            detail.push_str(&format!(
                "Unsaved documents ({}):\n{}\n\nKeep drafts saves recovery without changing files on disk.\n",
                dirty.len(),
                dirty.iter().take(20).cloned().collect::<Vec<_>>().join("\n")
            ));
        }
        if !terminals.is_empty() {
            detail.push_str(&format!(
                "\nThese terminal sessions and their running commands will stop:\n{}",
                terminals.join("\n")
            ));
        }
        self.modal = true;
        self.close.as_mut().unwrap().phase = Phase::Prompt;
        self.close.as_mut().unwrap().message =
            "Choose how to close projects in the confirmation dialog.".into();
        let choices = if has_drafts {
            vec!["Cancel", "Save all & close", "Keep drafts & close"]
        } else {
            vec!["Cancel", "Close project & stop terminals"]
        };
        let prompt = window.prompt(
            PromptLevel::Warning,
            if updating {
                "Restart Storm to install the update?"
            } else if quit {
                "Quit Storm?"
            } else {
                "Close project?"
            },
            Some(&detail),
            &choices,
            cx,
        );
        cx.spawn_in(window, async move |owner, cx| {
            let answer = prompt.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    this.modal = false;
                    if !this.close.as_ref().is_some_and(|j| j.revision == revision) {
                        return;
                    }
                    match answer {
                        Ok(1) if has_drafts => {
                            this.close.as_mut().unwrap().phase = Phase::Saving;
                            this.close.as_mut().unwrap().message =
                                "Saving files before closing…".into();
                            for tab in this.projects.iter().filter(|p| ids.contains(&p.id)) {
                                tab.workspace
                                    .update(cx, |w, cx| w.save_for_close(window, cx));
                            }
                        }
                        Ok(1) | Ok(2) => this.start_checkpoint(window, cx),
                        _ => this.cancel_close(cx),
                    }
                    cx.notify();
                })
            });
        })
        .detach();
        cx.notify();
        true
    }
    pub(super) fn cancel_close(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = self.close.take() {
            self.updates.preparing = false;
            if matches!(job.phase, Phase::Saving | Phase::Checkpoint) {
                for tab in self.projects.iter().filter(|p| job.ids.contains(&p.id)) {
                    tab.workspace.update(cx, |w, cx| w.freeze(false, cx));
                }
            }
            self.close_revision += 1;
            self.modal = false;
            cx.notify();
        }
    }
    fn fail_close(&mut self, error: String, cx: &mut Context<Self>) {
        self.cancel_close(cx);
        self.status = error;
        cx.notify();
    }
    fn start_checkpoint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(job) = &mut self.close else {
            return;
        };
        job.phase = Phase::Checkpoint;
        job.message = "Saving project recovery and workspace…".into();
        let (ids, purpose, revision) = (job.ids.clone(), job.purpose, job.revision);
        let mut receipts = vec![];
        for tab in self.projects.iter().filter(|p| ids.contains(&p.id)) {
            match tab.workspace.update(cx, |w, cx| w.close_checkpoint(cx)) {
                Ok(Some(receipt)) => receipts.push(receipt),
                Ok(None) => {}
                Err(e) => {
                    self.fail_close(format!("Cannot close project: {e:#}"), cx);
                    return;
                }
            }
        }
        receipts.push(self.settings_writer.save(self.settings.clone()));
        let mut manifest = self.snapshot();
        if purpose == Purpose::CloseProjects {
            for tab in self.projects.iter().filter(|p| ids.contains(&p.id)) {
                manifest.closed(&tab.root);
            }
        }
        // No project can be added, removed or activated during this transaction.
        self.manifest_revision += 1;
        cx.spawn_in(window, async move |owner, cx| {
            let mut result = Ok(());
            for receipt in receipts {
                if let Err(e) = receipt
                    .recv()
                    .await
                    .unwrap_or_else(|_| Err("Recovery writer stopped".into()))
                {
                    result = Err(e);
                    break;
                }
            }
            if result.is_ok() {
                let receipt =
                    owner.update(cx, |this, _| this.manifest_writer.save(manifest.clone()));
                result = match receipt {
                    Ok(receipt) => receipt
                        .recv()
                        .await
                        .unwrap_or_else(|_| Err("Workspace writer stopped".into())),
                    Err(e) => Err(e.to_string()),
                };
            }
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    if !this.close.as_ref().is_some_and(|j| j.revision == revision) {
                        return;
                    }
                    if let Err(error) = result {
                        this.fail_close(
                            format!("Close cancelled; drafts kept in open projects: {error}"),
                            cx,
                        );
                        return;
                    }
                    if purpose == Purpose::RestartForUpdate {
                        // Retain buffers and tools until the native installer terminates us.
                        // A late installation error can therefore unfreeze the intact IDE.
                        if this.updates.backend.install_after_checkpoint() {
                            this.updates.preparing = true;
                            this.manifest = manifest;
                            this.close.as_mut().unwrap().message =
                                "Installing update and restarting…".into();
                        } else {
                            this.fail_close(
                                "Update is no longer ready; projects remain open.".into(),
                                cx,
                            );
                        }
                        cx.notify();
                        return;
                    }
                    for tab in this.projects.iter().filter(|p| ids.contains(&p.id)) {
                        tab.workspace.update(cx, |w, cx| w.shutdown(cx));
                    }
                    this.manifest = manifest;
                    this.close = None;
                    if purpose == Purpose::Quit {
                        cx.quit();
                        return;
                    }
                    this.projects.retain(|p| !ids.contains(&p.id));
                    commands::update_menus(!this.projects.is_empty(), cx);
                    if this.active.is_some_and(|id| ids.contains(&id)) {
                        this.active = None;
                        if let Some(id) = this
                            .projects
                            .iter()
                            .find(|p| Some(&p.root) == this.manifest.active.as_ref())
                            .map(|p| p.id)
                        {
                            this.activate(id, window, cx);
                        } else {
                            this.focus.focus(window, cx);
                        }
                    }
                    this.status.clear();
                    this.check_recents(cx);
                    cx.notify();
                })
            });
        })
        .detach();
        cx.notify();
    }
}
