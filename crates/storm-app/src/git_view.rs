use gpui_kit::{
    component::{
        ActiveTheme, Sizable,
        button::{Button, ButtonVariants},
        input::{Editor, EditorState},
        label::Label,
    },
    *,
};
use std::{path::PathBuf, time::Duration};
pub struct GitView {
    root: PathBuf,
    report: storm_git::Status,
    diff: Entity<EditorState>,
    selected: Option<PathBuf>,
    revision: u64,
    busy: bool,
    message: String,
}
impl GitView {
    pub fn new(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let diff = cx.new(|cx| EditorState::new(window, cx).soft_wrap(false));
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
            report: Default::default(),
            diff,
            selected: None,
            revision: 0,
            busy: false,
            message: "Reading Git status…".into(),
        };
        this.refresh(window, cx);
        this
    }
    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let root = self.root.clone();
        let selected = self.selected.clone();
        self.revision += 1;
        let revision = self.revision;
        let work = cx.background_spawn(async move {
            let report = storm_git::status(&root)?;
            let change = selected
                .as_ref()
                .and_then(|path| report.changes.iter().find(|c| &c.path == path))
                .or_else(|| report.changes.first());
            let diff = change.map(|c| storm_git::diff(&report.root, c)).transpose();
            let diff = match diff {
                Ok(text) => text.unwrap_or_default(),
                Err(error) => format!("Cannot display diff: {error:#}"),
            };
            let selected = change.map(|c| c.path.clone());
            Ok::<_, anyhow::Error>((report, selected, diff))
        });
        cx.spawn_in(window, async move |owner, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    this.busy = false;
                    if revision != this.revision {
                        return;
                    }
                    match result {
                        Ok((report, selected, diff)) => {
                            this.message = format!(
                                "{} changed files · index / worktree",
                                report.changes.len()
                            );
                            this.report = report;
                            this.selected = selected;
                            if this.diff.read(cx).value().as_ref() != diff {
                                this.diff
                                    .update(cx, |state, cx| state.set_value(diff, window, cx));
                            }
                        }
                        Err(error) => this.message = format!("{error:#}"),
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }
    fn select(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.selected = Some(path);
        self.refresh(window, cx);
    }
}
impl Render for GitView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h_6()
                    .px_3()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(Label::new(self.message.clone())),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .id("git-changes")
                            .w(px(270.))
                            .h_full()
                            .overflow_y_scroll()
                            .border_r_1()
                            .border_color(cx.theme().border)
                            .children(self.report.changes.iter().map(|change| {
                                let path = change.path.clone();
                                let label = format!(
                                    "{}{}  {}",
                                    change.index,
                                    change.worktree,
                                    path.display()
                                );
                                Button::new(SharedString::from(path.display().to_string()))
                                    .ghost()
                                    .small()
                                    .w_full()
                                    .label(label)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.select(path.clone(), window, cx)
                                    }))
                            })),
                    )
                    .child(
                        div().flex_1().min_w_0().h_full().child(
                            Editor::new(&self.diff)
                                .readonly(true)
                                .bordered(false)
                                .size_full()
                                .font_family("Menlo")
                                .text_size(px(12.)),
                        ),
                    ),
            )
    }
}
