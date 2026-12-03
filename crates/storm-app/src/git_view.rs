use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        diff::{Diff, DiffFile, DiffMode, DiffState},
        input::{Input, InputState, Textarea, TextareaState},
        label::Label,
    },
    prelude::FluentBuilder,
    *,
};
use std::{path::PathBuf, time::Duration};
use storm_git::{Area, Operation, Patch, Repository, Status};
#[derive(Clone)]
pub struct Request {
    pub repository: Repository,
    pub operation: Operation,
    pub stamp: Vec<u8>,
}
pub enum GitEvent {
    Preview,
    FocusPreview,
    Updated,
    Open(PathBuf),
    Run(Request),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Changes,
    History,
    Branches,
}
#[derive(Clone, PartialEq, Eq)]
enum Selection {
    File(PathBuf, Area),
    Commit(String),
}
pub struct GitView {
    root: PathBuf,
    repository: Option<Repository>,
    report: Status,
    diff: Entity<DiffState>,
    patch: Option<Patch>,
    selected: Option<Selection>,
    displayed: Option<Selection>,
    page: Page,
    history: Vec<storm_git::Commit>,
    revision: u64,
    reading: bool,
    pub pending: bool,
    outcome: String,
    preview_error: String,
    preview_text: String,
    commit: Entity<TextareaState>,
    branch: Entity<InputState>,
    split: bool,
}
impl EventEmitter<GitEvent> for GitView {}
impl GitView {
    pub fn new(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let diff = cx.new(|cx| DiffState::new(Vec::<DiffFile>::new(), cx));
        let commit = cx.new(|cx| TextareaState::new(window, cx));
        let branch = cx.new(|cx| InputState::new(window, cx).placeholder("New branch name"));
        cx.spawn_in(window, async move |owner, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                if cx
                    .update(|window, cx| owner.update(cx, |this, cx| this.refresh(window, cx)))
                    .ok()
                    .and_then(Result::ok)
                    .is_none()
                {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            root,
            repository: None,
            report: Default::default(),
            diff,
            patch: None,
            selected: None,
            displayed: None,
            page: Page::Changes,
            history: Vec::new(),
            revision: 0,
            reading: false,
            pending: false,
            outcome: String::new(),
            preview_error: String::new(),
            preview_text: String::new(),
            commit,
            branch,
            split: false,
        };
        this.refresh(window, cx);
        this
    }
    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reading || self.pending {
            return;
        }
        self.reading = true;
        self.revision += 1;
        let revision = self.revision;
        let root = self.root.clone();
        let repository = self.repository.clone();
        let selected = self.selected.clone();
        let page = self.page;
        let work=cx.background_spawn(async move {
            let repository=repository.map_or_else(|| Repository::discover(&root),Ok)?;
            let report=repository.status()?;
            let history=if page==Page::History { repository.history()? } else { Vec::new() };
            let selected=if page==Page::History {
                selected.filter(|s| matches!(s,Selection::Commit(id) if history.iter().any(|c| &c.id==id))).or_else(|| history.first().map(|c| Selection::Commit(c.id.clone())))
            } else {
                selected.filter(|s| matches!(s,Selection::File(path,area) if report.changes.iter().any(|c| &c.path==path && if *area==Area::Index {c.staged()} else {c.unstaged()})))
                    .or_else(|| report.changes.first().map(|c| Selection::File(c.path.clone(),if c.unstaged() {Area::Worktree} else {Area::Index})))
            };
            let mut patch=None;
            let preview=match &selected {
                Some(Selection::File(path,area)) => repository.patch(report.changes.iter().find(|c| &c.path==path).unwrap(),*area).map(|p| { let text=p.text(); patch=Some(p);text }),
                Some(Selection::Commit(id)) => repository.commit_diff(id), None => Ok(String::new()),
            };
            Ok::<_,anyhow::Error>((repository,report,history,selected,patch,preview))
        });
        cx.spawn_in(window,async move |owner,cx| {
            let result=work.await;
            let _=cx.update(|window,cx| owner.update(cx,|this,cx| {
                this.reading=false;
                if revision!=this.revision { this.refresh(window,cx); return; }
                match result {
                    Ok((repository,report,history,selected,patch,preview)) => {
                        this.repository=Some(repository);this.report=report;this.history=history;this.displayed=selected.clone();this.selected=selected;
                        let preview_text=preview.as_ref().map(String::as_str).unwrap_or("").to_owned();
                        let (files,error)=match preview {
                            Ok(text) if text.is_empty() => (Vec::new(),String::new()),
                            Ok(text) => match DiffFile::parse(&text) { Ok(files)=>(files,String::new()),Err(e)=>(Vec::new(),format!("Cannot render diff: {e}. Whole-file actions remain available.")) },
                            Err(e)=>(Vec::new(),format!("Cannot read diff: {e:#}. Whole-file actions remain available.")),
                        };
                        // Avoid resetting scroll position on unchanged periodic refreshes.
                        if this.preview_text != preview_text || !error.is_empty() {
                            this.diff.update(cx, |state,cx| state.set_files(files,cx));
                            this.preview_text = preview_text;
                        }
                        this.patch=patch; this.preview_error=error;
                    }
                    Err(e) => { this.preview_error=format!("{e:#}"); this.repository=None; }
                }
                cx.emit(GitEvent::Updated);
                cx.notify();
            }));
        }).detach();
    }
    fn select(&mut self, selected: Selection, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.revision += 1;
        self.selected = Some(selected);
        self.refresh(window, cx);
        cx.emit(GitEvent::Preview);
        cx.notify();
    }
    fn page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.revision += 1;
        self.page = page;
        self.refresh(window, cx);
        if page == Page::History {
            cx.emit(GitEvent::Preview);
        }
        cx.notify();
    }
    fn run(&mut self, operation: Operation, cx: &mut Context<Self>) {
        if self.pending || self.reading {
            return;
        }
        let Some(repository) = self.repository.clone() else {
            return;
        };
        self.pending = true;
        self.outcome = format!("{}…", operation.label());
        cx.emit(GitEvent::Run(Request {
            repository,
            operation,
            stamp: self.report.stamp.clone(),
        }));
        cx.notify();
    }
    pub fn finish(
        &mut self,
        result: Result<String, String>,
        committed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending = false;
        if result.is_ok() && committed {
            self.commit
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.outcome = result.unwrap_or_else(|e| {
            format!("Operation failed: {e}\nRepository state is being refreshed.")
        });
        self.refresh(window, cx);
        cx.notify();
    }
    pub fn preview_tab(&self, dark: bool) -> (String, IconName, u32) {
        match &self.selected {
            Some(Selection::File(path, area)) => {
                let (icon, fallback) = crate::workspace::file_icon(path, dark);
                let color = self
                    .report
                    .changes
                    .iter()
                    .find(|c| &c.path == path)
                    .map_or(fallback, |c| status_color(c, dark));
                (
                    format!(
                        "{} · {}",
                        path.file_name().unwrap_or_default().to_string_lossy(),
                        if *area == Area::Index {
                            "Staged diff"
                        } else {
                            "Working diff"
                        }
                    ),
                    icon,
                    color,
                )
            }
            Some(Selection::Commit(id)) => (
                format!("Commit {} · diff", &id[..id.len().min(8)]),
                IconName::GitBranch,
                if dark { 0x7db6ea } else { 0x326ca8 },
            ),
            None => (
                "Git diff".into(),
                IconName::GitBranch,
                if dark { 0x9ca9bb } else { 0x667386 },
            ),
        }
    }
    pub fn render_preview(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let disabled = self.pending || self.reading || self.repository.is_none();
        let selected_change = match &self.selected {
            Some(Selection::File(path, area)) => self
                .report
                .changes
                .iter()
                .find(|c| &c.path == path)
                .map(|c| (c.clone(), *area)),
            _ => None,
        };
        let mut toolbar = div().flex().items_center().gap_2().px_2().h_8().child(
            Button::new("git-diff-mode")
                .ghost()
                .small()
                .label(if self.split {
                    "Unified diff"
                } else {
                    "Side by side"
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.split = !this.split;
                    this.diff.update(cx, |state, cx| {
                        state.set_mode(
                            if this.split {
                                DiffMode::Split
                            } else {
                                DiffMode::Unified
                            },
                            cx,
                        )
                    });
                    cx.notify();
                })),
        );
        if let Some((change, area)) = selected_change.filter(|_| self.page != Page::History) {
            let open = self.report.root.join(&change.path);
            let stage = change.clone();
            toolbar = toolbar
                .child(
                    Button::new("git-open-file")
                        .ghost()
                        .small()
                        .label("Open file")
                        .disabled(self.pending)
                        .on_click(
                            cx.listener(move |_, _, _, cx| cx.emit(GitEvent::Open(open.clone()))),
                        ),
                )
                .child(
                    Button::new("git-stage-file")
                        .small()
                        .label(if area == Area::Index {
                            "Unstage file"
                        } else if change.conflicted() {
                            "Mark resolved (stage)"
                        } else {
                            "Stage file"
                        })
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.run(
                                if area == Area::Index {
                                    Operation::Unstage(stage.clone())
                                } else {
                                    Operation::Stage(stage.clone())
                                },
                                cx,
                            )
                        })),
                );
        }
        let mut hunks = div()
            .id("git-hunks")
            .min_w_0()
            .flex_shrink_0()
            .flex()
            .gap_1()
            .px_2()
            .overflow_x_scroll();
        if let Some(patch) = self.patch.as_ref().filter(|_| self.page != Page::History) {
            for (index, hunk) in patch.hunks.iter().enumerate() {
                let patch = patch.clone();
                hunks = hunks.child(
                    Button::new(("hunk", index))
                        .small()
                        .ghost()
                        .label(format!(
                            "{} {}",
                            if patch.area == Area::Index {
                                "Unstage"
                            } else {
                                "Stage"
                            },
                            hunk.header
                        ))
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.run(
                                Operation::Hunk {
                                    patch: patch.clone(),
                                    index,
                                },
                                cx,
                            )
                        })),
                );
            }
            if patch.hunks.is_empty() {
                hunks = hunks.child(div().text_xs().child(
                    "Whole-file staging for additions, removals, renames, binaries and conflicts",
                ));
            }
        }
        div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(hunks)
            .when(!self.preview_error.is_empty(), |el| {
                el.child(
                    div()
                        .p_2()
                        .text_sm()
                        .child(Label::new(self.preview_error.clone())),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .when(self.selected == self.displayed, |body| {
                        body.child(
                            Diff::new(&self.diff)
                                .size_full()
                                .font_family("Menlo")
                                .text_size(px(12.)),
                        )
                    })
                    .when(self.selected != self.displayed, |body| {
                        body.child(div().p_4().child("Loading diff…"))
                    }),
            )
            .when(self.selected.is_none(), |body| {
                body.child(div().p_4().child("No changes to show"))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.emit(GitEvent::FocusPreview)),
            )
            .into_any_element()
    }
    fn change_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div().flex().flex_col().gap_1();
        for (title, area, conflicts) in [
            ("Conflicts", Area::Worktree, true),
            ("Unstaged", Area::Worktree, false),
            ("Staged", Area::Index, false),
        ] {
            let changes: Vec<_> = self
                .report
                .changes
                .iter()
                .filter(|c| {
                    c.conflicted() == conflicts
                        && if area == Area::Index {
                            c.staged()
                        } else {
                            c.unstaged()
                        }
                })
                .collect();
            if changes.is_empty() {
                continue;
            }
            list = list.child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{title} ({})", changes.len())),
            );
            for change in changes {
                let selected = Selection::File(change.path.clone(), area);
                let active = self.selected.as_ref() == Some(&selected);
                let (icon, _) = crate::workspace::file_icon(&change.path, cx.theme().is_dark());
                let color = status_color(change, cx.theme().is_dark());
                let label = format!(
                    "{title} · {}{} {}",
                    change.index,
                    change.worktree,
                    change.path.display()
                );
                list = list.child(
                    Button::new(SharedString::from(format!(
                        "{title}:{}",
                        change.path.display()
                    )))
                    .ghost()
                    .small()
                    .w_full()
                    .selected(active)
                    .justify_start()
                    .icon(Icon::new(icon).size_4().text_color(rgb(color)))
                    .accessibility_label(label.clone())
                    .tooltip(label)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(color))
                            .child(change.path.display().to_string()),
                    )
                    .disabled(self.pending)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select(selected.clone(), window, cx)
                    })),
                );
            }
        }
        if self.report.changes.is_empty() {
            list = list.child(div().p_3().text_sm().child("Working tree clean"));
        }
        list.into_any_element()
    }
}
impl Render for GitView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.pending || self.reading || self.repository.is_none();
        let summary = format!(
            "{} · {}{}{}",
            self.report.branch,
            self.report
                .upstream
                .as_ref()
                .map_or("no upstream".into(), |u| format!(
                    "{u} ↑{} ↓{}",
                    self.report.ahead, self.report.behind
                )),
            if self.report.state.is_empty() {
                ""
            } else {
                " · "
            },
            self.report.state
        );
        let mut controls = div()
            .id("git-controls")
            .overflow_x_scroll()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .child(
                Button::new("git-changes-page")
                    .ghost()
                    .small()
                    .label("Changes")
                    .selected(self.page == Page::Changes)
                    .disabled(self.pending)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.page(Page::Changes, window, cx)),
                    ),
            )
            .child(
                Button::new("git-history-page")
                    .ghost()
                    .small()
                    .label("History")
                    .selected(self.page == Page::History)
                    .disabled(self.pending)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.page(Page::History, window, cx)),
                    ),
            )
            .child(
                Button::new("git-branches-page")
                    .ghost()
                    .small()
                    .label("Branches")
                    .selected(self.page == Page::Branches)
                    .disabled(self.pending)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.page(Page::Branches, window, cx)),
                    ),
            )
            .child(
                Button::new("git-show-diff")
                    .ghost()
                    .small()
                    .label("Show diff")
                    .disabled(self.selected.is_none())
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(GitEvent::Preview))),
            )
            .child(div().flex_1().min_w_0().text_xs().child(summary))
            .child(
                Button::new("git-pull")
                    .ghost()
                    .small()
                    .label("Pull · ff only")
                    .disabled(disabled || self.report.upstream.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.run(Operation::Pull, cx))),
            );
        for remote in &self.report.remotes {
            let fetch = remote.clone();
            let push = remote.clone();
            controls = controls
                .child(
                    Button::new(SharedString::from(format!("fetch-{remote}")))
                        .ghost()
                        .small()
                        .label(format!("Fetch {remote}"))
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.run(Operation::Fetch(fetch.clone()), cx)
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("push-{remote}")))
                        .ghost()
                        .small()
                        .label(format!("Push {remote}"))
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.run(Operation::Push(push.clone()), cx)
                        })),
                );
        }
        let left = match self.page {
            Page::Changes => self.change_list(cx),
            Page::History => div()
                .flex()
                .flex_col()
                .children(self.history.iter().map(|commit| {
                    let id = commit.id.clone();
                    let active = self.selected == Some(Selection::Commit(id.clone()));
                    Button::new(SharedString::from(id.clone()))
                        .ghost()
                        .small()
                        .w_full()
                        .selected(active)
                        .label(format!(
                            "{} {} · {}",
                            &id[..8],
                            commit.subject,
                            commit.author
                        ))
                        .disabled(self.pending)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select(Selection::Commit(id.clone()), window, cx)
                        }))
                }))
                .when(self.history.is_empty(), |el| {
                    el.child(div().p_2().child("No commits yet"))
                })
                .into_any_element(),
            Page::Branches => div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .child(Input::new(&self.branch).small())
                .child(
                    Button::new("git-create-branch")
                        .small()
                        .label("Create branch")
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.run(
                                Operation::CreateBranch(
                                    this.branch.read(cx).value().trim().to_owned(),
                                ),
                                cx,
                            )
                        })),
                )
                .children(self.report.branches.iter().map(|branch| {
                    let branch = branch.clone();
                    Button::new(SharedString::from(format!("branch-{branch}")))
                        .ghost()
                        .small()
                        .w_full()
                        .label(format!("Switch to {branch}"))
                        .selected(self.report.branch == branch)
                        .disabled(disabled || self.report.branch == branch)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.run(Operation::SwitchBranch(branch.clone()), cx)
                        }))
                }))
                .into_any_element(),
        };
        let commit_panel = div()
            .id("git-commit-panel")
            .w(px(320.))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .p_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .text_xs()
                    .child("Commit message · staged changes only"),
            )
            .child(
                Textarea::new(&self.commit)
                    .h(px(64.))
                    .w_full()
                    .font_family("Menlo")
                    .text_size(px(12.)),
            )
            .child(
                Button::new("git-commit")
                    .small()
                    .w_full()
                    .label("Commit staged")
                    .disabled(
                        disabled
                            || !self.report.changes.iter().any(|c| c.staged())
                            || self.report.changes.iter().any(|c| c.conflicted()),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.run(
                            Operation::Commit(this.commit.read(cx).value().to_string()),
                            cx,
                        )
                    })),
            );
        let sidebar = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .id("git-file-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(left),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(controls)
            .when(!self.outcome.is_empty(), |el| {
                el.child(
                    div()
                        .id("git-outcome")
                        .px_2()
                        .max_h(px(64.))
                        .overflow_y_scroll()
                        .text_xs()
                        .child(Label::new(self.outcome.clone())),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(sidebar)
                    .when(self.page == Page::Changes, |body| body.child(commit_panel)),
            )
    }
}

// Status colors follow the same contrast levels as the project tree in both themes.
fn status_color(change: &storm_git::Change, dark: bool) -> u32 {
    if change.index == '?' {
        if dark { 0xed928e } else { 0xb44c48 }
    } else if change.index == 'A' && !change.conflicted() {
        if dark { 0x8ac99b } else { 0x347a48 }
    } else if dark {
        0x7db6ea
    } else {
        0x326ca8
    }
}

pub struct GitPreview {
    git: Entity<GitView>,
    _subscription: Subscription,
}
impl GitPreview {
    pub fn new(git: Entity<GitView>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&git, |_, _, cx| cx.notify());
        Self {
            git,
            _subscription: subscription,
        }
    }
}
impl Render for GitPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.git.update(cx, |git, cx| git.render_preview(cx))
    }
}
