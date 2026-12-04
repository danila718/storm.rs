mod branch_menu;
mod log;
mod preview;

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
    Run(Box<Request>),
}
#[derive(Clone, PartialEq, Eq)]
enum Selection {
    File(PathBuf, Area),
    CommitFile(String, storm_git::CommitFile),
}
pub struct GitView {
    root: PathBuf,
    repository: Option<Repository>,
    report: Status,
    diff: Entity<DiffState>,
    patch: Option<Patch>,
    selected: Option<Selection>,
    displayed: Option<Selection>,
    filter: Option<String>,
    selected_commit: Option<String>,
    details: Option<storm_git::CommitDetails>,
    log_limit: usize,
    history: Vec<storm_git::Commit>,
    revision: u64,
    reading: bool,
    visible: bool,
    pub pending: bool,
    outcome: String,
    preview_error: String,
    preview_text: String,
    commit: Entity<TextareaState>,
    branch_search: Entity<InputState>,
    log_search: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
    split: bool,
}
impl EventEmitter<GitEvent> for GitView {}
impl GitView {
    pub fn new(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let diff = cx.new(|cx| DiffState::new(Vec::<DiffFile>::new(), cx));
        let commit = cx.new(|cx| TextareaState::new(window, cx));
        let branch_search = cx.new(|cx| InputState::new(window, cx).placeholder("Branch…"));
        let log_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Text, author or hash…"));
        let subscriptions = [&branch_search, &log_search]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |_, _, _: &component::input::InputEvent, cx| {
                    cx.notify()
                })
            })
            .collect();
        cx.spawn_in(window, async move |owner, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                if cx
                    .update(|window, cx| {
                        owner.update(cx, |this, cx| {
                            if this.visible {
                                this.refresh(window, cx);
                            }
                        })
                    })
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
            filter: None,
            selected_commit: None,
            details: None,
            log_limit: 200,
            history: Vec::new(),
            revision: 0,
            reading: false,
            visible: true,
            pending: false,
            outcome: String::new(),
            preview_error: String::new(),
            preview_text: String::new(),
            commit,
            branch_search,
            log_search,
            _subscriptions: subscriptions,
            split: false,
        };
        this.refresh(window, cx);
        this
    }
    pub fn set_visible(&mut self, visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.visible = visible;
        if visible {
            self.refresh(window, cx);
        }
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
        let filter = self.filter.clone();
        let selected_commit = self.selected_commit.clone();
        let limit = self.log_limit;
        let work = cx.background_spawn(async move {
            let repository = repository.map_or_else(|| Repository::discover(&root), Ok)?;
            let report = repository.status()?;
            let filter =
                filter.filter(|f| report.refs.iter().any(|b| &b.reference == f && !b.current));
            // None follows the current branch, including checkout and detached HEAD.
            let history = repository.log(Some(filter.as_deref().unwrap_or("HEAD")), limit)?;
            let selected_commit = selected_commit
                .filter(|id| history.iter().any(|c| &c.id == id))
                .or_else(|| history.first().map(|c| c.id.clone()));
            let details = selected_commit
                .as_ref()
                .map(|id| repository.commit_details(id))
                .transpose()?;
            let selected = selected.filter(|s| match s {
                Selection::File(path, area) => report.changes.iter().any(|c| {
                    &c.path == path
                        && if *area == Area::Index {
                            c.staged()
                        } else {
                            c.unstaged()
                        }
                }),
                Selection::CommitFile(_, _) => true,
            });
            let mut patch = None;
            let preview = match &selected {
                Some(Selection::File(path, area)) => repository
                    .patch(
                        report.changes.iter().find(|c| &c.path == path).unwrap(),
                        *area,
                    )
                    .and_then(|p| {
                        let text = repository.preview_patch(&p.change, p.area);
                        patch = Some(p);
                        text
                    }),
                Some(Selection::CommitFile(id, file)) => {
                    repository.commit_file_diff(id, Some(file))
                }
                None => Ok(String::new()),
            };
            let preview_text = preview
                .as_ref()
                .map(String::as_str)
                .unwrap_or("")
                .to_owned();
            // Full-context patches can be large; parse them off the UI thread too.
            let (files, error) = match preview {
                Ok(text) if text.is_empty() => (Vec::new(), String::new()),
                Ok(text) => match preview::parse(&text) {
                    Ok(files) => (files, String::new()),
                    Err(e) => (
                        Vec::new(),
                        format!("Cannot render diff: {e}. Whole-file actions remain available."),
                    ),
                },
                Err(e) => (
                    Vec::new(),
                    format!("Cannot read diff: {e:#}. Whole-file actions remain available."),
                ),
            };
            Ok::<_, anyhow::Error>((
                repository,
                report,
                history,
                filter,
                selected_commit,
                details,
                selected,
                patch,
                preview_text,
                files,
                error,
            ))
        });
        cx.spawn_in(window, async move |owner, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    this.reading = false;
                    if revision != this.revision {
                        this.refresh(window, cx);
                        return;
                    }
                    let changed = match result {
                        Ok((
                            repository,
                            report,
                            history,
                            filter,
                            selected_commit,
                            details,
                            selected,
                            patch,
                            preview_text,
                            files,
                            error,
                        )) => {
                            let changed = this.repository.is_none()
                                || this.report != report
                                || this.history != history
                                || this.filter != filter
                                || this.selected_commit != selected_commit
                                || this.details != details
                                || this.displayed != selected
                                || this.preview_text != preview_text
                                || this.preview_error != error;
                            this.filter = filter;
                            this.selected_commit = selected_commit;
                            this.details = details;
                            this.repository = Some(repository);
                            this.report = report;
                            this.history = history;
                            this.displayed = selected.clone();
                            this.selected = selected;
                            // Avoid resetting scroll position on unchanged periodic refreshes.
                            if this.preview_text != preview_text || this.preview_error != error {
                                this.diff.update(cx, |state, cx| state.set_files(files, cx));
                                this.preview_text = preview_text;
                            }
                            this.patch = patch;
                            this.preview_error = error;
                            changed
                        }
                        Err(e) => {
                            let error = format!("{e:#}");
                            let changed = this.repository.is_some() || this.preview_error != error;
                            this.preview_error = error;
                            this.repository = None;
                            changed
                        }
                    };
                    if changed {
                        cx.emit(GitEvent::Updated);
                        cx.notify();
                    }
                })
            });
        })
        .detach();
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
    fn select_commit(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.revision += 1;
        self.selected_commit = Some(id);
        self.details = None;
        self.refresh(window, cx);
        cx.notify();
    }
    fn filter_branch(
        &mut self,
        reference: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending {
            return;
        }
        self.filter = reference;
        self.selected_commit = None;
        self.details = None;
        self.revision += 1;
        self.refresh(window, cx);
        cx.notify();
    }
    fn run(&mut self, operation: Operation, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let Some(repository) = self.repository.clone() else {
            return;
        };
        self.revision += 1;
        self.pending = true;
        self.outcome = format!("{}…", operation.label());
        cx.emit(GitEvent::Run(Box::new(Request {
            repository,
            operation,
            stamp: self.report.stamp.clone(),
        })));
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
            Some(Selection::CommitFile(id, file)) => {
                let (icon, _) = crate::workspace::file_icon(&file.path, dark);
                (
                    format!(
                        "{} · {}",
                        file.path.file_name().unwrap_or_default().to_string_lossy(),
                        &id[..id.len().min(8)]
                    ),
                    icon,
                    commit_color(file.status, dark),
                )
            }
            None => (
                "Git diff".into(),
                IconName::GitBranch,
                if dark { 0x9ca9bb } else { 0x667386 },
            ),
        }
    }
    pub fn render_preview(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let disabled = self.pending || self.repository.is_none() || self.selected != self.displayed;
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
        if let Some((change, area)) = selected_change {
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
        if let Some(patch) = self.patch.as_ref() {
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

fn commit_color(status: char, dark: bool) -> u32 {
    match (status, dark) {
        ('A', true) => 0x8ac99b,
        ('A', false) => 0x347a48,
        ('D', true) => 0xed928e,
        ('D', false) => 0xb44c48,
        (_, true) => 0x7db6ea,
        (_, false) => 0x326ca8,
    }
}

pub struct GitChanges {
    git: Entity<GitView>,
    _subscription: Subscription,
}
impl GitChanges {
    pub fn new(git: Entity<GitView>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&git, |_, _, cx| cx.notify());
        Self {
            git,
            _subscription: subscription,
        }
    }
}
impl Render for GitChanges {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.git.update(cx, |git, cx| git.render_changes(cx))
    }
}
