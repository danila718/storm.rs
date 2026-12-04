use super::*;
use component::{
    resizable::{h_resizable, resizable_panel},
    tooltip::Tooltip,
};
use std::sync::Arc;
mod graph;

impl GitView {
    pub(super) fn render_changes(&mut self, cx: &mut Context<Self>) -> AnyElement {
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
                            .child("Commit message · staged files"),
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
                            .label("Commit staged")
                            .disabled(
                                disabled
                                    || (!self.report.changes.iter().any(|c| c.staged())
                                        && !self.report.state.contains("merge"))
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
    fn outcome_view(&self, cx: &App) -> AnyElement {
        div()
            .id("git-outcome")
            .max_h(px(64.))
            .overflow_y_scroll()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .when(!self.outcome.is_empty(), |el| {
                el.px_2().py_1().child(Label::new(self.outcome.clone()))
            })
            .when(
                self.repository.is_none() && !self.preview_error.is_empty(),
                |el| el.p_2().child(Label::new(self.preview_error.clone())),
            )
            .into_any_element()
    }
    fn render_log(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.log_search.read(cx).value().to_lowercase();
        let graphs = graph::rows(&self.history);
        let commits: Arc<Vec<_>> = Arc::new(
            self.history
                .iter()
                .cloned()
                .zip(graphs)
                .filter(|(c, _)| {
                    format!("{} {} {}", c.id, c.subject, c.author)
                        .to_lowercase()
                        .contains(&query)
                })
                .collect(),
        );
        let filtered = !query.is_empty();
        let owner = cx.entity().downgrade();
        let selected = self.selected_commit.clone();
        let header = self
            .filter
            .as_deref()
            .map(|r| {
                r.strip_prefix("refs/heads/")
                    .or_else(|| r.strip_prefix("refs/remotes/"))
                    .unwrap_or(r)
            })
            .unwrap_or(&self.report.branch);
        div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .h_9()
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.log_search).small()),
                    )
                    .child(
                        div()
                            .max_w(px(180.))
                            .truncate()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(header.to_owned()),
                    ),
            )
            .child(
                uniform_list("git-commits", commits.len(), move |range, _, cx| {
                    range
                        .map(|index| {
                            let (commit, graph) = &commits[index];
                            let id = commit.id.clone();
                            let owner = owner.clone();
                            let active = selected.as_ref() == Some(&id);
                            let tooltip = format!(
                                "{}\n{}\n{} · {}",
                                commit.subject, commit.id, commit.author, commit.date
                            );
                            div()
                                .id(SharedString::from(id.clone()))
                                .role(Role::Button)
                                .aria_label(format!("Commit {} · {}", &id[..8], commit.subject))
                                .w_full()
                                .h(px(28.))
                                .flex()
                                .items_center()
                                .gap_2()
                                .pr_2()
                                .min_w_0()
                                .cursor_pointer()
                                .when(active, |el| el.bg(cx.theme().accent))
                                .hover(|s| s.bg(cx.theme().accent))
                                .text_size(px(12.))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(tooltip.clone()).build(window, cx)
                                })
                                .child(graph::render(graph.clone(), filtered))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .child(commit.subject.clone()),
                                        )
                                        .when(!commit.decorations.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .max_w(px(160.))
                                                    .px_1()
                                                    .rounded_sm()
                                                    .bg(cx.theme().muted)
                                                    .text_color(cx.theme().link)
                                                    .text_xs()
                                                    .truncate()
                                                    .child(commit.decorations.clone()),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .w(px(100.))
                                        .flex_shrink_0()
                                        .truncate()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(commit.author.clone()),
                                )
                                .child(
                                    div()
                                        .w(px(100.))
                                        .flex_shrink_0()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(commit.date.chars().take(10).collect::<String>()),
                                )
                                .on_click(move |_, window, cx| {
                                    let _ = owner.update(cx, |this, cx| {
                                        this.select_commit(id.clone(), window, cx)
                                    });
                                })
                        })
                        .collect()
                })
                .flex_1()
                .min_h_0(),
            )
            .when(self.history.is_empty(), |el| {
                el.child(div().p_3().text_sm().child(
                    if self.reading && self.repository.is_none() {
                        "Loading commits…"
                    } else {
                        "No commits"
                    },
                ))
            })
            .child(
                div()
                    .h_7()
                    .px_2()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{} commits", self.history.len()))
                    .when(
                        self.history.len() >= self.log_limit && self.log_limit < 2000,
                        |el| {
                            el.child(
                                Button::new("more-commits")
                                    .ghost()
                                    .small()
                                    .label("Load more")
                                    .disabled(self.pending)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.log_limit = (this.log_limit + 200).min(2000);
                                        this.revision += 1;
                                        this.refresh(window, cx);
                                    })),
                            )
                        },
                    )
                    .when(self.log_limit == 2000, |el| {
                        el.child(" · latest 2000; select a branch to narrow the log")
                    }),
            )
            .into_any_element()
    }
    fn render_commit_files(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut files = div().flex().flex_col();
        let mut parent = None;
        if let Some(details) = &self.details {
            let mut sorted = details.files.clone();
            sorted.sort_by(|a, b| a.path.cmp(&b.path));
            for file in sorted {
                let directory = file
                    .path
                    .parent()
                    .unwrap_or(std::path::Path::new(""))
                    .to_path_buf();
                if parent.as_ref() != Some(&directory) {
                    if !directory.as_os_str().is_empty() {
                        files = files.child(
                            div()
                                .h_7()
                                .px_2()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(Icon::new(IconName::FolderOpen).size_3())
                                .child(directory.display().to_string()),
                        );
                    }
                    parent = Some(directory);
                }
                let selection = Selection::CommitFile(details.id.clone(), file.clone());
                let active = self.selected.as_ref() == Some(&selection);
                let (icon, _) = crate::workspace::file_icon(&file.path, cx.theme().is_dark());
                let color = rgb(commit_color(file.status, cx.theme().is_dark()));
                let label = format!(
                    "{} · {}{}",
                    file.status,
                    file.path.display(),
                    file.original
                        .as_ref()
                        .map(|p| format!(" ← {}", p.display()))
                        .unwrap_or_default()
                );
                files = files.child(
                    Button::new(SharedString::from(format!(
                        "commit-file:{}",
                        file.path.display()
                    )))
                    .ghost()
                    .small()
                    .w_full()
                    .justify_start()
                    .selected(active)
                    .icon(Icon::new(icon).size_4().text_color(color))
                    .accessibility_label(label.clone())
                    .tooltip(label)
                    .child(
                        div().min_w_0().flex_1().truncate().text_color(color).child(
                            file.path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                        ),
                    )
                    .disabled(self.pending)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select(selection.clone(), window, cx)
                    })),
                );
            }
        }
        div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div().h_9().px_2().flex().items_center().text_xs().child(
                    self.details
                        .as_ref()
                        .map(|d| {
                            format!(
                                "Changed files ({}){}",
                                d.files.len(),
                                if d.merge { " · first parent" } else { "" }
                            )
                        })
                        .unwrap_or("Select a commit".into()),
                ),
            )
            .child(
                div()
                    .id("commit-files")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(files),
            )
            .when_some(self.details.as_ref(), |el, details| {
                el.child(
                    div()
                        .id("commit-message")
                        .max_h(px(110.))
                        .overflow_y_scroll()
                        .p_2()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .text_xs()
                        .child(
                            div()
                                .truncate()
                                .text_color(cx.theme().muted_foreground)
                                .child(details.id.clone()),
                        )
                        .child(Label::new(details.message.clone())),
                )
            })
            .into_any_element()
    }
}
impl Render for GitView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.pending || self.repository.is_none();
        let mut toolbar = div()
            .id("git-log-toolbar")
            .h_8()
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .overflow_x_scroll()
            .flex_shrink_0()
            .child(div().text_xs().child(format!(
                "{}{}",
                self.report.branch,
                if self.report.state.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", self.report.state)
                }
            )))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        self.report
                            .upstream
                            .as_ref()
                            .map(|u| format!("{u} ↑{} ↓{}", self.report.ahead, self.report.behind))
                            .unwrap_or_default(),
                    ),
            )
            .child(div().flex_1())
            .child(
                Button::new("show-working-changes")
                    .small()
                    .ghost()
                    .label("Working changes")
                    .on_click(|_, w, cx| {
                        crate::commands::dispatch(storm_core::CommandId::ShowChanges, w, cx)
                    }),
            );
        for remote in &self.report.remotes {
            let fetch = remote.clone();
            let push = remote.clone();
            toolbar = toolbar
                .child(
                    Button::new(SharedString::from(format!("fetch-{remote}")))
                        .small()
                        .ghost()
                        .label(format!("Fetch {remote}"))
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.run(Operation::Fetch(fetch.clone()), cx)
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("push-{remote}")))
                        .small()
                        .ghost()
                        .label(format!("Push {remote}"))
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.run(Operation::Push(push.clone()), cx)
                        })),
                );
        }
        let branches = self.render_branches(cx);
        let log = self.render_log(cx);
        let files = self.render_commit_files(cx);
        div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("git-log-columns")
                        .child(
                            resizable_panel()
                                .size(px(240.))
                                .size_range(px(150.)..Pixels::MAX)
                                .child(branches),
                        )
                        .child(
                            resizable_panel()
                                .size_range(px(260.)..Pixels::MAX)
                                .child(log),
                        )
                        .child(
                            resizable_panel()
                                .size(px(300.))
                                .size_range(px(190.)..Pixels::MAX)
                                .child(files),
                        ),
                ),
            )
            .child(self.outcome_view(cx))
    }
}
