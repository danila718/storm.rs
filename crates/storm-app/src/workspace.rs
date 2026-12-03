use crate::commands;
use gpui_kit::{
    component::{
        ActiveTheme, Selectable, Sizable, Theme, ThemeMode, WindowExt,
        button::{Button, ButtonVariants},
        command::{Command, CommandItem, CommandState},
        label::Label,
        resizable::{ResizableState, h_resizable, resizable_panel, v_resizable},
    },
    *,
};
use storm_core::{BottomPanel, CommandId, ProjectContext, Settings, ThemePreference};
use storm_platform::SettingsWriter;

pub struct Workspace {
    settings: Settings,
    writer: SettingsWriter,
    project: Option<ProjectContext>,
    focus: FocusHandle,
    palette: Entity<CommandState>,
    opening_project: bool,
    save_revision: u64,
    status: SharedString,
}

impl Workspace {
    pub fn new(
        settings: Settings,
        writer: SettingsWriter,
        project: Option<ProjectContext>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        focus.focus(window, cx);
        let mut workspace = Self {
            settings,
            writer,
            project,
            focus,
            palette: cx.new(|cx| CommandState::new(window, cx)),
            opening_project: false,
            save_revision: 0,
            status: "Ready".into(),
        };
        workspace.persist(cx);
        workspace
    }

    pub fn apply_theme(settings: &Settings, cx: &mut App) {
        let mode = match settings.theme {
            ThemePreference::Dark => ThemeMode::Dark,
            ThemePreference::Light => ThemeMode::Light,
        };
        Theme::change(mode, None, cx);
    }

    pub fn dispatch(&mut self, command: CommandId, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            CommandId::OpenProject => {
                self.open_project(cx);
                return;
            }
            CommandId::CommandPalette => {
                self.open_palette(window, cx);
                return;
            }
            CommandId::Quit => {
                cx.quit();
                return;
            }
            CommandId::ToggleSidebar => {
                self.settings.sidebar_visible = !self.settings.sidebar_visible
            }
            CommandId::ToggleBottomPanel => {
                self.settings.bottom_visible = !self.settings.bottom_visible
            }
            CommandId::ShowTerminal => {
                self.settings.bottom_panel = BottomPanel::Terminal;
                self.settings.bottom_visible = true;
            }
            CommandId::ShowGit => {
                self.settings.bottom_panel = BottomPanel::Git;
                self.settings.bottom_visible = true;
            }
            CommandId::ToggleTheme => {
                self.settings.theme = match self.settings.theme {
                    ThemePreference::Dark => ThemePreference::Light,
                    ThemePreference::Light => ThemePreference::Dark,
                };
                Self::apply_theme(&self.settings, cx);
            }
        }
        tracing::info!(?command, "Command completed");
        self.persist(cx);
        cx.notify();
    }

    fn persist(&mut self, cx: &mut Context<Self>) {
        self.save_revision += 1;
        let revision = self.save_revision;
        let receipt = self.writer.save(self.settings.clone());
        cx.spawn(async move |owner, cx| {
            let result = receipt
                .recv()
                .await
                .unwrap_or_else(|_| Err("Settings writer stopped".into()));
            let _ = owner.update(cx, |this, cx| {
                if revision != this.save_revision {
                    return;
                }
                this.status = match result {
                    Ok(()) => "Ready".into(),
                    Err(error) => format!("Settings were not saved: {error}").into(),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn open_project(&mut self, cx: &mut Context<Self>) {
        if self.opening_project {
            return;
        }
        self.opening_project = true;
        self.status = "Choose a project folder…".into();
        cx.notify();
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open project".into()),
        });
        let executor = cx.background_executor().clone();
        cx.spawn(async move |owner, cx| {
            let result = async {
                let paths = selection.await??;
                let Some(path) = paths.and_then(|paths| paths.into_iter().next()) else {
                    return Ok::<_, anyhow::Error>(None);
                };
                executor
                    .spawn(async move { storm_project::open_project(&path) })
                    .await
                    .map(Some)
            }
            .await;
            let _ = owner.update(cx, |this, cx| {
                this.opening_project = false;
                match result {
                    Ok(Some(project)) => {
                        tracing::info!(root = %project.root.display(), "Project opened");
                        this.project = Some(project);
                        this.status = "Project opened".into();
                    }
                    Ok(None) => this.status = "Ready".into(),
                    Err(error) => {
                        tracing::error!(%error, "Cannot open project");
                        this.status = format!("Cannot open project: {error:#}").into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette
            .update(cx, |state, cx| state.set_query("", window, cx));
        let state = self.palette.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let state = state.clone();
            dialog
                .close_button(false)
                .p_0()
                .content(move |content, _, _| {
                    content.child(
                        Command::new(&state)
                            .large()
                            .bordered(false)
                            .placeholder("Search commands…")
                            .items(
                                CommandId::ALL
                                    .into_iter()
                                    .filter(|command| *command != CommandId::CommandPalette)
                                    .map(|command| {
                                        CommandItem::new()
                                            .label(command.label())
                                            .action(commands::action(command))
                                    }),
                            )
                            .on_confirm(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    )
                })
        });
        self.palette.update(cx, |state, cx| state.focus(window, cx));
    }

    fn command_button(id: &'static str, label: &'static str, command: CommandId) -> Button {
        Button::new(id)
            .ghost()
            .small()
            .label(label)
            .on_click(move |_, window, cx| commands::dispatch(command, window, cx))
    }

    fn sidebar(&self, cx: &App) -> impl IntoElement + use<> {
        let name = self
            .project
            .as_ref()
            .map(|project| {
                project
                    .root
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_else(|| "No project open".into());
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().sidebar)
            .child(
                div()
                    .h_10()
                    .px_4()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(Label::new("PROJECT")),
            )
            .child(div().px_4().py_2().child(Label::new(name)))
            .child(div().px_3().py_2().child(Self::command_button(
                "sidebar-open",
                "Open folder…",
                CommandId::OpenProject,
            )))
    }

    fn editor(&self, cx: &App) -> impl IntoElement + use<> {
        let description = self
            .project
            .as_ref()
            .map(|p| p.root.display().to_string())
            .unwrap_or_else(|| "Open a folder to start your workspace.".into());
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().background)
            .child(
                div()
                    .h_10()
                    .px_4()
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(Label::new("Welcome")),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .p_8()
                    .child(div().text_3xl().child(Label::new("storm.rs")))
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child(Label::new(description)),
                    )
                    .child(
                        Button::new("welcome-open")
                            .primary()
                            .label("Open project…")
                            .on_click(|_, window, cx| {
                                commands::dispatch(CommandId::OpenProject, window, cx)
                            }),
                    )
                    .child(Self::command_button(
                        "welcome-commands",
                        "Search commands…",
                        CommandId::CommandPalette,
                    )),
            )
    }

    fn bottom(&self, cx: &App) -> impl IntoElement + use<> {
        let (title, description) = match self.settings.bottom_panel {
            BottomPanel::Terminal => (
                "No terminal sessions",
                "Terminal integration is not connected yet.",
            ),
            BottomPanel::Git => (
                "No repository connected",
                "Git integration is not connected yet.",
            ),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().background)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .h_10()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("terminal-tab")
                            .ghost()
                            .small()
                            .label("Terminal")
                            .selected(self.settings.bottom_panel == BottomPanel::Terminal)
                            .on_click(|_, window, cx| {
                                commands::dispatch(CommandId::ShowTerminal, window, cx)
                            }),
                    )
                    .child(
                        Button::new("git-tab")
                            .ghost()
                            .small()
                            .label("Git")
                            .selected(self.settings.bottom_panel == BottomPanel::Git)
                            .on_click(|_, window, cx| {
                                commands::dispatch(CommandId::ShowGit, window, cx)
                            }),
                    )
                    .child(div().flex_1())
                    .child(Self::command_button(
                        "hide-bottom",
                        "Hide panel",
                        CommandId::ToggleBottomPanel,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap_2()
                    .px_6()
                    .child(Label::new(title))
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child(Label::new(description)),
                    ),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sidebar = self.sidebar(cx);
        let editor = self.editor(cx);
        let bottom = self.bottom(cx);
        let layout = h_resizable("workspace-columns")
            .on_resize(cx.listener(|this, state: &Entity<ResizableState>, _, cx| {
                if let Some(width) = state.read(cx).sizes().first() {
                    let width = f32::from(*width).round().clamp(180., 480.) as u16;
                    if width != this.settings.sidebar_width {
                        this.settings.sidebar_width = width;
                        this.persist(cx);
                    }
                }
            }))
            .child(
                resizable_panel()
                    .visible(self.settings.sidebar_visible)
                    .size(px(f32::from(self.settings.sidebar_width)))
                    .size_range(px(180.)..px(480.))
                    .fixed()
                    .child(sidebar),
            )
            .child(
                resizable_panel().child(
                    v_resizable("workspace-rows")
                        .on_resize(cx.listener(|this, state: &Entity<ResizableState>, _, cx| {
                            if let Some(height) = state.read(cx).sizes().get(1) {
                                let height = f32::from(*height).round().clamp(120., 600.) as u16;
                                if height != this.settings.bottom_height {
                                    this.settings.bottom_height = height;
                                    this.persist(cx);
                                }
                            }
                        }))
                        .child(
                            resizable_panel()
                                .size_range(px(200.)..Pixels::MAX)
                                .child(editor),
                        )
                        .child(
                            resizable_panel()
                                .visible(self.settings.bottom_visible)
                                .size(px(f32::from(self.settings.bottom_height)))
                                .size_range(px(120.)..px(600.))
                                .fixed()
                                .child(bottom),
                        ),
                ),
            );
        div()
            .id("workspace")
            .role(Role::Group)
            .aria_label("Workspace")
            .track_focus(&self.focus)
            .key_context("Workspace")
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_size(px(f32::from(self.settings.font_size)))
            .child(
                div()
                    .h_11()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(Self::command_button(
                        "toggle-sidebar",
                        "Project",
                        CommandId::ToggleSidebar,
                    ))
                    .child(div().flex_1())
                    .child(Self::command_button(
                        "commands",
                        "Commands",
                        CommandId::CommandPalette,
                    ))
                    .child(Self::command_button(
                        "theme",
                        "Switch theme",
                        CommandId::ToggleTheme,
                    )),
            )
            .child(div().flex_1().min_h_0().child(layout))
            .child(
                div()
                    .h_7()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .text_xs()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(Label::new(self.status.clone()))
                    .child(Label::new(concat!(
                        "storm.rs  ·  ",
                        env!("CARGO_PKG_VERSION")
                    ))),
            )
    }
}
