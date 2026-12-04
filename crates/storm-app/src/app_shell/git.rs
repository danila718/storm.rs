use super::*;
use crate::{
    git_view::{GitView, Request},
    workspace::External,
};

impl AppShell {
    pub(super) fn run_git(
        &mut self,
        id: ProjectId,
        git: Entity<GitView>,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let participants: Vec<_> = self
            .projects
            .iter()
            .filter(|p| p.id == id || p.root.starts_with(&request.repository.root))
            .map(|p| (p.id, p.workspace.clone()))
            .collect();
        if self.close.as_ref().is_some_and(|c| c.blocks_switch())
            || self.git_roots.contains(&request.repository.root)
            || participants.iter().any(|(_, w)| !w.read(cx).git_ready())
        {
            git.update(cx, |g, cx| {
                g.finish(
                    Err("Finish the current operation in this worktree before running Git".into()),
                    false,
                    window,
                    cx,
                )
            });
            return;
        }
        let dirty: Vec<_> = participants
            .iter()
            .filter_map(|(_, w)| {
                let docs = w.read(cx).git_dirty(&request, cx);
                (!docs.is_empty()).then(|| (w.clone(), docs))
            })
            .collect();
        if !dirty.is_empty() {
            self.modal = true;
            let names = dirty
                .iter()
                .map(|(w, docs)| {
                    format!(
                        "{}: {} unsaved document(s)",
                        w.read(cx).root().display(),
                        docs.len()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            let detail = format!(
                "{names}\n\nGit affects these projects in the same worktree. Save files, review the refreshed changes, then repeat the operation. Cancel keeps all drafts."
            );
            let prompt = window.prompt(
                PromptLevel::Warning,
                "Save files before this Git operation?",
                Some(&detail),
                &["Cancel", "Save files"],
                cx,
            );
            cx.spawn_in(window, async move |owner, cx| {
                let answer = prompt.await;
                let _ = cx.update(|window, cx| {
                    owner.update(cx, |this, cx| {
                        this.modal = false;
                        git.update(cx, |g, cx| {
                            g.finish(
                                Ok(
                                    "Git operation paused. Review changes and repeat the action."
                                        .into(),
                                ),
                                false,
                                window,
                                cx,
                            )
                        });
                        if answer == Ok(1) {
                            for (workspace, docs) in dirty {
                                workspace
                                    .update(cx, |w, cx| w.save_git_documents(docs, window, cx));
                            }
                        }
                        cx.notify();
                    })
                });
            })
            .detach();
            return;
        }
        let root = request.repository.root.clone();
        self.git_roots.push(root.clone());
        let changes = request.operation.changes_worktree();
        let participants: Vec<_> = participants
            .into_iter()
            .map(|(id, w)| {
                let buffers = w.update(cx, |w, cx| w.prepare_git(changes, cx));
                (id, w, buffers)
            })
            .collect();
        let paths: Vec<Vec<_>> = participants
            .iter()
            .map(|(_, _, buffers)| buffers.iter().map(|b| b.snapshot.path.clone()).collect())
            .collect();
        let load_root = root.clone();
        let committed = matches!(request.operation, storm_git::Operation::Commit(_));
        let work = cx.background_spawn(async move {
            let result = request
                .repository
                .execute(&request.operation, &request.stamp)
                .map_err(|e| format!("{e:#}"));
            // Even a failed command may have changed files through hooks or partial merge.
            let files: Vec<Vec<_>> = paths
                .into_iter()
                .map(|paths| {
                    paths
                        .into_iter()
                        .map(|path| {
                            storm_project::load_file(&load_root, &path)
                                .map(|f| f.text)
                                .map_err(|e| {
                                    if !path.try_exists().unwrap_or(true) {
                                        External::Deleted
                                    } else {
                                        External::Unreadable(format!("{e:#}"))
                                    }
                                })
                        })
                        .collect()
                })
                .collect();
            (result, files)
        });
        cx.spawn_in(window, async move |owner, cx| {
            let (result, files) = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    this.git_roots.retain(|p| p != &root);
                    for ((id, workspace, buffers), files) in participants.into_iter().zip(files) {
                        if this
                            .projects
                            .iter()
                            .any(|p| p.id == id && p.workspace == workspace)
                        {
                            workspace.update(cx, |w, cx| {
                                w.finish_git(buffers, files, result.is_ok(), window, cx)
                            });
                        }
                    }
                    git.update(cx, |g, cx| g.finish(result, committed, window, cx));
                    cx.notify();
                })
            });
        })
        .detach();
    }
}
