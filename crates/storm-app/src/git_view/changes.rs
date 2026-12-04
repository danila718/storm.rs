use super::*;
use component::checkbox::Checkbox;
use storm_git::Change;

impl GitView {
    pub(super) fn render_changes(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let selected = self
            .report
            .changes
            .iter()
            .filter(|change| change.staged())
            .count();
        let disabled = self.pending || self.repository.is_none();
        div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} · {} changes",
                        self.report.branch,
                        self.report.changes.len()
                    )),
            )
            .child(
                div()
                    .id("working-changes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(self.change_list(cx)),
            )
            .child(
                div()
                    .p_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .mb_1()
                            .child("Commit message · selected changes"),
                    )
                    .child(
                        Textarea::new(&self.commit)
                            .h(px(90.))
                            .w_full()
                            .text_size(px(12.)),
                    )
                    .child(
                        Button::new("git-commit")
                            .small()
                            .w_full()
                            .label(format!("Commit selected ({selected})"))
                            .disabled(
                                disabled
                                    || (selected == 0 && !self.report.state.contains("merge"))
                                    || self.report.changes.iter().any(|c| c.conflicted()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.run(
                                    Operation::Commit(this.commit.read(cx).value().to_string()),
                                    cx,
                                )
                            })),
                    ),
            )
            .child(self.outcome_view(cx))
            .into_any_element()
    }
    fn change_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div().flex().flex_col();
        for title in ["Conflicts", "Changes", "Untracked"] {
            let mut changes: Vec<_> = self
                .report
                .changes
                .iter()
                .filter(|change| match title {
                    "Conflicts" => change.conflicted(),
                    "Untracked" => change.index == '?',
                    _ => !change.conflicted() && change.index != '?',
                })
                .collect();
            if changes.is_empty() {
                continue;
            }
            changes.sort_by_cached_key(|change| {
                (file_name(change).to_lowercase(), change.path.clone())
            });
            let label = format!("{title} ({})", changes.len());
            if title == "Untracked" {
                list = list.child(
                    Button::new("git-untracked-toggle")
                        .ghost()
                        .small()
                        .w_full()
                        .justify_start()
                        .icon(if self.untracked_expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .child(div().flex_1().text_left().child(label))
                        .accessibility_label(if self.untracked_expanded {
                            "Collapse untracked files"
                        } else {
                            "Expand untracked files"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.untracked_expanded = !this.untracked_expanded;
                            cx.notify();
                        })),
                );
                if !self.untracked_expanded {
                    continue;
                }
            } else {
                list = list.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(label),
                );
            }
            for change in changes {
                list = list.child(self.change_row(change, cx));
            }
        }
        if self.report.changes.is_empty() {
            list = list.child(div().p_3().text_sm().child("Working tree clean"));
        }
        list.into_any_element()
    }

    fn change_row(&self, change: &Change, cx: &mut Context<Self>) -> AnyElement {
        let current_area = match &self.selected {
            Some(Selection::File(path, area)) if path == &change.path => Some(*area),
            _ => None,
        };
        let selected = Selection::File(change.path.clone(), preview_area(change, current_area));
        let (icon, _) = crate::workspace::file_icon(&change.path, cx.theme().is_dark());
        let color = status_color(change, cx.theme().is_dark());
        let partial = change.staged() && change.unstaged();
        let mut description = format!(
            "{}{} {}",
            change.index,
            change.worktree,
            change.path.display()
        );
        if let Some(original) = &change.original {
            description.push_str(&format!(" (from {})", original.display()));
        }
        let hint = if change.conflicted() {
            "Resolve conflicts before selecting this file"
        } else if partial {
            "Partially selected; click to include all changes. Open Selected changes to unstage."
        } else if change.staged() {
            "Exclude from commit"
        } else {
            "Include in commit"
        };
        let stage = change.clone();
        div()
            .flex()
            .items_center()
            .pl_2()
            .gap_1()
            .w_full()
            .min_w_0()
            .child(
                Checkbox::new(SharedString::from(format!(
                    "git-check:{}",
                    change.path.display()
                )))
                .small()
                .checked(change.staged())
                .indeterminate(partial)
                .disabled(self.pending || self.repository.is_none() || change.conflicted())
                .accessibility_label(format!("Include {} in commit", change.path.display()))
                .tooltip(SharedString::from(format!("{hint}\n{description}")))
                .on_change(cx.listener(move |this, checked, _, cx| {
                    this.run(
                        if *checked {
                            Operation::Stage(stage.clone())
                        } else {
                            Operation::Unstage(stage.clone())
                        },
                        cx,
                    );
                })),
            )
            .child(
                Button::new(SharedString::from(format!(
                    "git-change:{}",
                    change.path.display()
                )))
                .ghost()
                .small()
                .flex_1()
                .min_w_0()
                .justify_start()
                .selected(current_area.is_some())
                .icon(Icon::new(icon).size_4().text_color(rgb(color)))
                .accessibility_label(description.clone())
                .tooltip(description)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(color))
                        .child(file_name(change)),
                )
                .disabled(self.pending)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select(selected.clone(), window, cx);
                })),
            )
            .into_any_element()
    }
}

fn file_name(change: &Change) -> String {
    change
        .path
        .file_name()
        .unwrap_or(change.path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub(super) fn preview_area(change: &Change, preferred: Option<Area>) -> Area {
    match preferred {
        Some(Area::Index) if change.staged() => Area::Index,
        Some(Area::Worktree) if change.unstaged() => Area::Worktree,
        _ if change.unstaged() => Area::Worktree,
        _ => Area::Index,
    }
}
