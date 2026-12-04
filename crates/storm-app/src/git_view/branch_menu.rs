use super::*;
use component::{
    WindowExt,
    dialog::{DialogAction, DialogClose, DialogFooter},
    menu::{ContextMenuExt, PopupMenuItem},
};
use storm_git::Branch;

fn branch_priority(branch: &Branch, default: Option<&str>) -> u8 {
    if branch.current {
        0
    } else if Some(branch.reference.as_str()) == default {
        1
    } else if !branch.is_remote() {
        2
    } else {
        3
    }
}

impl GitView {
    pub(super) fn render_branches(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.branch_search.read(cx).value().to_lowercase();
        let disabled = self.pending || self.repository.is_none();
        let default = self.report.default_branch.as_deref();
        let mut branches: Vec<_> = self
            .report
            .refs
            .iter()
            .filter(|b| b.name.to_lowercase().contains(&query))
            .collect();
        branches.sort_by(|a, b| {
            branch_priority(a, default)
                .cmp(&branch_priority(b, default))
                .then_with(|| a.name.cmp(&b.name))
        });
        let mut list = div().flex().flex_col();
        // A named current branch is shown once, with its normal context menu.
        // Keep a HEAD row only for detached/unborn repositories.
        if self.repository.is_some() && !self.report.refs.iter().any(|b| b.current) {
            list = list.child(
                Button::new("head-branch")
                    .small()
                    .ghost()
                    .w_full()
                    .justify_start()
                    .label(format!("HEAD ({})", self.report.branch))
                    .selected(self.filter.is_none())
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, w, cx| this.filter_branch(None, w, cx))),
            );
        }
        for (section, title) in [(0, ""), (2, "Local"), (3, "Remote")] {
            let group: Vec<_> = branches
                .iter()
                .copied()
                .filter(|b| {
                    let priority = branch_priority(b, default);
                    if section == 0 {
                        priority < 2
                    } else {
                        priority == section
                    }
                })
                .collect();
            if group.is_empty() {
                continue;
            }
            if !title.is_empty() {
                list = list.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(title),
                );
            }
            for branch in group {
                let reference = branch.reference.clone();
                let is_default = Some(reference.as_str()) == default;
                let selected = if branch.current {
                    self.filter.is_none()
                } else {
                    self.filter.as_deref() == Some(&reference)
                };
                let filter = (!branch.current).then_some(reference);
                let owner = cx.entity().downgrade();
                let branch = branch.clone();
                let branch_for_menu = branch.clone();
                let current = self.report.branch.clone();
                let item =
                    Button::new(SharedString::from(format!("branch:{}", branch.reference)))
                        .ghost()
                        .small()
                        .w_full()
                        .justify_start()
                        .icon(Icon::new(IconName::GitBranch).size_3().text_color(
                            if branch.current {
                                cx.theme().link
                            } else {
                                cx.theme().muted_foreground
                            },
                        ))
                        .accessibility_label(format!(
                            "{}{}{}",
                            branch.name,
                            if branch.current { " (current)" } else { "" },
                            if is_default { " (default)" } else { "" }
                        ))
                        .tooltip(format!(
                            "{}\n{}\nRight-click for branch actions",
                            branch.name, branch.id
                        ))
                        .selected(selected)
                        .disabled(disabled)
                        .child(div().min_w_0().flex_1().truncate().child(format!(
                            "{}{}",
                            if branch.current {
                                "● "
                            } else if is_default {
                                "★ "
                            } else {
                                ""
                            },
                            branch.name
                        )))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.filter_branch(filter.clone(), w, cx)
                        }));
                list = list.child(
                    div()
                        .id(SharedString::from(format!(
                            "branch-menu:{}",
                            branch.reference
                        )))
                        .child(item)
                        .context_menu(move |mut menu, _, _| {
                            let b = &branch_for_menu;
                            for (action, label, inactive) in [
                                (
                                    BranchAction::Checkout,
                                    "Checkout".to_owned(),
                                    b.current || (!b.is_remote() && b.worktree.is_some()),
                                ),
                                (
                                    BranchAction::Create,
                                    format!("New branch from {}…", b.name),
                                    false,
                                ),
                                (
                                    BranchAction::Merge,
                                    format!("Merge {} into {}…", b.name, current),
                                    b.current || current.starts_with("detached "),
                                ),
                                (
                                    BranchAction::Update,
                                    if b.is_remote() {
                                        "Update (fetch remote)".into()
                                    } else {
                                        "Update from upstream (fast-forward)".into()
                                    },
                                    !b.is_remote()
                                        && (b.upstream.is_none()
                                            || (!b.current && b.worktree.is_some())),
                                ),
                                (
                                    BranchAction::Delete,
                                    if b.is_remote() {
                                        "Delete remote branch…".into()
                                    } else {
                                        "Delete branch…".into()
                                    },
                                    !b.is_remote() && (b.current || b.worktree.is_some()),
                                ),
                            ] {
                                let owner = owner.clone();
                                let branch = b.clone();
                                let mut item = PopupMenuItem::new(label)
                                    .disabled(disabled || inactive)
                                    .on_click(move |_, window, cx| {
                                        let _ = owner.update(cx, |this, cx| {
                                            this.branch_action(action, branch.clone(), window, cx)
                                        });
                                    });
                                if action == BranchAction::Delete {
                                    menu = menu.separator();
                                    item = item.danger();
                                }
                                menu = menu.item(item);
                            }
                            menu
                        }),
                );
            }
        }
        div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .h_9()
                    .px_2()
                    .flex()
                    .items_center()
                    .child(Input::new(&self.branch_search).small()),
            )
            .child(
                div()
                    .id("git-branches")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list),
            )
            .into_any_element()
    }
    fn branch_action(
        &mut self,
        action: BranchAction,
        branch: Branch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending {
            return;
        }
        match action {
            BranchAction::Checkout => self.run(Operation::Checkout(branch), cx),
            BranchAction::Update => self.run(Operation::Update(branch), cx),
            BranchAction::Create => {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("New branch name"));
                let owner = cx.entity().downgrade();
                window.open_dialog(cx, move |dialog, _, _| {
                    let content = input.clone();
                    let input = input.clone();
                    let owner = owner.clone();
                    let branch = branch.clone();
                    dialog
                        .title(format!("New branch from {}", branch.name))
                        .footer(
                            DialogFooter::new()
                                .child(DialogClose::new().trigger(|b| b.label("Cancel")))
                                .child(
                                    DialogAction::new().child(
                                        Button::new("create-branch")
                                            .primary()
                                            .label("Create branch"),
                                    ),
                                ),
                        )
                        .content(move |c, _, _| c.child(Input::new(&content)))
                        .on_ok(move |_, _, cx| {
                            let name = input.read(cx).value().trim().to_owned();
                            if name.is_empty() {
                                return false;
                            }
                            let _ = owner.update(cx, |this, cx| {
                                this.run(
                                    Operation::CreateBranchFrom {
                                        name,
                                        source: branch.clone(),
                                    },
                                    cx,
                                )
                            });
                            true
                        })
                });
            }
            BranchAction::Merge | BranchAction::Delete => {
                let target = self.report.branch.clone();
                let head = self.report.head.clone();
                let (title, detail, button) = if action == BranchAction::Merge {
                    (format!("Merge {} into {}?",branch.name,target),"The current branch receives the selected branch. Conflicts will remain available in Working changes.".to_owned(),"Merge")
                } else if branch.is_remote() {
                    (
                        format!("Delete {} on the remote?", branch.name),
                        format!(
                            "This removes {} from {}. Deletion is rejected if the remote branch has changed since this view.",
                            branch.remote_ref.as_deref().unwrap_or("this branch"),
                            branch.remote.as_deref().unwrap_or("the remote")
                        ),
                        "Delete remote branch",
                    )
                } else {
                    (
                        format!("Delete local branch {}?", branch.name),
                        "Git will refuse to delete an unmerged or checked-out branch.".into(),
                        "Delete branch",
                    )
                };
                let prompt = window.prompt(
                    PromptLevel::Warning,
                    &title,
                    Some(&detail),
                    &["Cancel", button],
                    cx,
                );
                cx.spawn(async move |owner, cx| {
                    if !matches!(prompt.await, Ok(1)) {
                        return;
                    }
                    let _ = owner.update(cx, |this, cx| {
                        if this.report.branch != target || this.report.head != head {
                            this.outcome =
                                "Current branch changed; review and repeat the action".into();
                            cx.notify();
                            return;
                        }
                        this.run(
                            if action == BranchAction::Merge {
                                Operation::Merge(branch)
                            } else {
                                Operation::DeleteBranch(branch)
                            },
                            cx,
                        );
                    });
                })
                .detach();
            }
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum BranchAction {
    Checkout,
    Create,
    Merge,
    Update,
    Delete,
}
