use crate::terminal_view::TerminalView;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Selectable, Sizable,
        button::{Button, ButtonVariants},
    },
    prelude::FluentBuilder,
    *,
};
use std::path::PathBuf;
use storm_terminal::Session;

const MAX_SESSIONS: usize = 8;
struct Tab {
    id: usize,
    view: Option<Entity<TerminalView>>,
    error: Option<String>,
    _subscription: Option<Subscription>,
}
pub struct TerminalPanel {
    root: PathBuf,
    tabs: Vec<Tab>,
    active: Option<usize>,
    next_id: usize,
    focus: FocusHandle,
    error: Option<String>,
    visible: bool,
    closed: bool,
    frozen: bool,
}
impl TerminalPanel {
    pub fn new(root: PathBuf, visible: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut panel = Self {
            root,
            tabs: Vec::new(),
            active: None,
            next_id: 1,
            focus: cx.focus_handle(),
            error: None,
            visible,
            closed: false,
            frozen: false,
        };
        panel.new_session(window, cx);
        panel
    }
    pub fn running_names(&self, cx: &App) -> Vec<String> {
        self.tabs
            .iter()
            .filter(|t| t.error.is_none() && t.view.as_ref().is_none_or(|v| !v.read(cx).exited()))
            .map(|t| {
                format!(
                    "Shell {}{}",
                    t.id,
                    if t.view.is_none() { " (starting)" } else { "" }
                )
            })
            .collect()
    }
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        for tab in &self.tabs {
            if let Some(view) = &tab.view {
                view.update(cx, |v, cx| v.set_visible(visible, cx));
            }
        }
        if visible {
            cx.notify();
        }
    }
    pub fn set_frozen(&mut self, frozen: bool, cx: &mut Context<Self>) {
        self.frozen = frozen;
        for tab in &self.tabs {
            if let Some(view) = &tab.view {
                view.update(cx, |v, cx| v.set_frozen(frozen, cx));
            }
        }
        cx.notify();
    }
    pub fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.closed = true;
        self.tabs.clear();
        self.active = None;
        cx.notify();
    }
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        if !self.visible {
            return;
        }
        if let Some(view) = self
            .active
            .and_then(|id| self.tabs.iter().find(|t| t.id == id))
            .and_then(|t| t.view.as_ref())
        {
            view.update(cx, |view, cx| view.focus(window, cx));
        } else {
            self.focus.focus(window, cx);
        }
    }
    pub fn new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed || self.frozen {
            return;
        }
        if self.tabs.len() >= MAX_SESSIONS {
            self.error = Some(format!(
                "Maximum {MAX_SESSIONS} sessions; close one to start another."
            ));
            cx.notify();
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab {
            id,
            view: None,
            error: None,
            _subscription: None,
        });
        self.active = Some(id);
        self.start(id, window, cx);
    }
    fn start(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible {
            self.focus.focus(window, cx);
        }
        self.error = None;
        let root = self.root.clone();
        let work = cx.background_spawn(async move {
            let shell = std::env::var_os("SHELL")
                .map(PathBuf::from)
                .unwrap_or_else(|| "/bin/zsh".into());
            Session::start(&root, &shell)
        });
        cx.spawn_in(window, async move |owner, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    if this.closed {
                        return;
                    }
                    let Some(tab) = this.tabs.iter_mut().find(|tab| tab.id == id) else {
                        return;
                    };
                    match result {
                        Ok(session) => {
                            let view = cx.new(|cx| TerminalView::new(session, window, cx));
                            view.update(cx, |v, cx| {
                                v.set_visible(this.visible, cx);
                                v.set_frozen(this.frozen, cx);
                            });
                            tab._subscription = Some(cx.observe(&view, |this, _, cx| {
                                if this.visible {
                                    cx.notify();
                                }
                            }));
                            if this.visible
                                && this.active == Some(id)
                                && this.focus.is_focused(window)
                            {
                                view.update(cx, |view, cx| view.focus(window, cx));
                            }
                            tab.view = Some(view);
                        }
                        Err(error) => tab.error = Some(format!("Could not start shell: {error:#}")),
                    }
                    cx.notify();
                })
            });
        })
        .detach();
        cx.notify();
    }
    pub fn close_active(&mut self, restart: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed || self.frozen {
            return;
        }
        let Some(id) = self.active else {
            if restart {
                self.new_session(window, cx);
            }
            return;
        };
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        if tab
            .view
            .as_ref()
            .is_some_and(|view| !view.read(cx).exited())
        {
            let prompt = window.prompt(
                PromptLevel::Warning,
                if restart {
                    "Restart this terminal?"
                } else {
                    "Close this terminal?"
                },
                Some("The shell and its running foreground command will be stopped."),
                &["Cancel", if restart { "Restart" } else { "Close terminal" }],
                cx,
            );
            cx.spawn_in(window, async move |owner, cx| {
                if prompt.await == Ok(1) {
                    let _ = cx.update(|window, cx| {
                        owner.update(cx, |this, cx| this.remove(id, restart, window, cx))
                    });
                }
            })
            .detach();
        } else {
            self.remove(id, restart, window, cx);
        }
    }
    fn remove(&mut self, id: usize, restart: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        self.tabs.remove(index);
        // A restart gets a fresh id: results of an older pending start cannot attach to it.
        if restart {
            self.new_session(window, cx);
        } else if self.active == Some(id) {
            self.active = self
                .tabs
                .get(index.min(self.tabs.len().saturating_sub(1)))
                .map(|tab| tab.id);
            self.focus(window, cx);
        }
        self.error = None;
        cx.notify();
    }
    pub fn cycle(&mut self, direction: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.is_empty() {
            return;
        }
        let index = self
            .tabs
            .iter()
            .position(|t| Some(t.id) == self.active)
            .unwrap_or(0);
        let index = (index as isize + direction).rem_euclid(self.tabs.len() as isize) as usize;
        self.active = Some(self.tabs[index].id);
        self.focus(window, cx);
        cx.notify();
    }
}
impl Render for TerminalPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = self
            .tabs
            .iter()
            .map(|tab| {
                let id = tab.id;
                let status = tab.view.as_ref().map(|v| v.read(cx));
                let title = status
                    .map(|view| view.title())
                    .filter(|title| !title.is_empty())
                    .unwrap_or("Shell");
                let suffix = if status.is_some_and(|v| v.exited()) {
                    " · exited"
                } else if tab.error.is_some() {
                    " · error"
                } else if status.is_none() {
                    " · starting"
                } else {
                    ""
                };
                Button::new(("shell-tab", id))
                    .ghost()
                    .small()
                    .label(format!(
                        "{id}: {}{suffix}",
                        title.chars().take(24).collect::<String>()
                    ))
                    .selected(self.active == Some(id))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active = Some(id);
                        this.focus(window, cx);
                        cx.notify();
                    }))
            })
            .collect::<Vec<_>>();
        let active = self
            .active
            .and_then(|id| self.tabs.iter().find(|tab| tab.id == id));
        let content = active
            .and_then(|tab| tab.view.clone())
            .map(IntoElement::into_any_element)
            .unwrap_or_else(|| {
                div()
                    .p_4()
                    .child(active.and_then(|tab| tab.error.clone()).unwrap_or_else(|| {
                        if active.is_some() {
                            "Starting shell…".into()
                        } else {
                            "No terminal sessions. Use New terminal to open one.".into()
                        }
                    }))
                    .into_any_element()
            });
        div()
            .id("terminal-panel")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h_8()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .id("terminal-tabs")
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .overflow_x_scroll()
                            .children(tabs),
                    )
                    .child(
                        Button::new("new-terminal-session")
                            .ghost()
                            .small()
                            .label("+ New")
                            .disabled(self.frozen || self.tabs.len() >= MAX_SESSIONS)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.new_session(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("close-terminal-session")
                            .ghost()
                            .small()
                            .label("Close")
                            .disabled(self.frozen || self.active.is_none())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_active(false, window, cx)
                            })),
                    ),
            )
            .when_some(self.error.clone(), |element, error| {
                element.child(
                    div()
                        .px_2()
                        .text_xs()
                        .text_color(rgb(0xe06c75))
                        .child(error),
                )
            })
            .child(div().flex_1().min_h_0().child(content))
    }
}

#[cfg(test)]
impl TerminalPanel {
    pub(crate) fn test_view(&self) -> Option<Entity<TerminalView>> {
        self.tabs.first().and_then(|t| t.view.clone())
    }
}
