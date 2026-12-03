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
    document: Option<Entity<storm_editor::Document>>,
    document_subscription: Option<Subscription>,
    terminal: Option<Entity<crate::terminal_view::TerminalView>>,
    git: Option<Entity<crate::git_view::GitView>>,
    lsp: Option<storm_lsp::Client>,
    generation: u64,
    trusted: bool,
    opening_file: bool,
    saving: bool,
    starting_tools: bool,
    starting_terminal: bool,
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
            document: None,
            document_subscription: None,
            terminal: None,
            git: None,
            lsp: None,
            generation: 0,
            trusted: false,
            opening_file: false,
            saving: false,
            starting_tools: false,
            starting_terminal: false,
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
            CommandId::Complete => {
                if let Some(document) = &self.document {
                    let buffer = document.read(cx).buffer.clone();
                    buffer.update(cx, |editor, cx| editor.show_completions(window, cx));
                }
                return;
            }
            CommandId::OpenFile => {
                self.open_file(window, cx);
                return;
            }
            CommandId::SaveFile => {
                self.save_file(window, cx);
                return;
            }
            CommandId::StartTools => {
                self.start_tools(window, cx);
                return;
            }
            CommandId::RestartTerminal => {
                self.restart_terminal(cx);
                return;
            }
            CommandId::RefreshGit => {
                if let Some(git) = &self.git {
                    git.update(cx, |git, cx| git.refresh(window, cx));
                }
                return;
            }
            CommandId::OpenProject => {
                self.open_project(cx);
                return;
            }
            CommandId::CommandPalette => {
                self.open_palette(window, cx);
                return;
            }
            CommandId::Quit => {
                if self.can_close(cx) {
                    cx.quit();
                }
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
                if let Some(terminal) = &self.terminal {
                    terminal.update(cx, |terminal, cx| terminal.focus(window, cx));
                }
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
                if let Err(error) = result {
                    this.status = format!("Settings were not saved: {error}").into();
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_project(&mut self, cx: &mut Context<Self>) {
        if self.opening_project || !self.can_close(cx) {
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
                        if !this.can_close(cx) {
                            return;
                        }
                        this.generation += 1;
                        this.document = None;
                        this.document_subscription = None;
                        this.terminal = None;
                        this.git = None;
                        this.lsp = None;
                        this.trusted = false;
                        this.starting_tools = false;
                        this.starting_terminal = false;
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

    pub fn can_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.saving
            || self
                .document
                .as_ref()
                .is_some_and(|doc| doc.read(cx).dirty(cx))
        {
            self.status = "Save the current file before closing or switching (Cmd+S).".into();
            cx.notify();
            false
        } else {
            true
        }
    }

    fn open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening_file || !self.can_close(cx) {
            return;
        }
        let Some(project) = &self.project else {
            self.status = "Open a project folder first.".into();
            cx.notify();
            return;
        };
        let root = project.root.clone();
        let generation = self.generation;
        self.opening_file = true;
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open file in project".into()),
        });
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |owner, cx| {
            let result = async {
                let paths = selection.await??;
                let Some(path) = paths.and_then(|paths| paths.into_iter().next()) else {
                    return Ok::<_, anyhow::Error>(None);
                };
                executor
                    .spawn(async move { storm_project::load_file(&root, &path) })
                    .await
                    .map(Some)
            }
            .await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    this.opening_file = false;
                    if generation != this.generation || !this.can_close(cx) {
                        return;
                    }
                    match result {
                        Ok(Some(file)) => {
                            let doc = cx.new(|cx| {
                                storm_editor::Document::new(file.path, file.text, window, cx)
                            });
                            this.document_subscription =
                                Some(cx.subscribe(&doc, |_, _, _: &storm_editor::Changed, cx| {
                                    cx.notify()
                                }));
                            doc.update(cx, |doc, cx| doc.focus(window, cx));
                            this.document = Some(doc);
                            this.attach_completion(cx);
                            this.status =
                                "File opened · Cmd+S save · Ctrl+Alt+Space complete".into();
                        }
                        Ok(None) => {}
                        Err(error) => this.status = format!("Cannot open file: {error:#}").into(),
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }

    fn save_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(document) = self.document.clone() else {
            return;
        };
        let snapshot = document.read(cx).snapshot(cx);
        let previous = document.read(cx).baseline();
        let saved = snapshot.clone();
        self.saving = true;
        self.status = "Saving…".into();
        cx.notify();
        let work = cx.background_spawn(async move {
            storm_project::save_file(&snapshot.path, &previous, &snapshot.text)
        });
        cx.spawn_in(window, async move |owner, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    this.saving = false;
                    match result {
                        Ok(()) => {
                            document.update(cx, |doc, cx| doc.saved(&saved, cx));
                            this.status = "Saved".into();
                            if let Some(git) = &this.git {
                                git.update(cx, |git, cx| git.refresh(window, cx));
                            }
                        }
                        Err(error) => this.status = format!("Not saved: {error:#}").into(),
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }

    fn attach_completion(&self, cx: &mut Context<Self>) {
        if let (Some(document), Some(client)) = (&self.document, &self.lsp) {
            document.update(cx, |doc, cx| {
                if doc.path.extension().is_some_and(|ext| ext == "php") {
                    doc.completions(
                        std::rc::Rc::new(crate::completion::PhpCompletion {
                            buffer: doc.buffer.downgrade(),
                            client: client.clone(),
                            id: doc.id,
                            path: doc.path.clone(),
                            version: doc.version.clone(),
                        }),
                        cx,
                    );
                }
            });
        }
    }

    fn start_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.starting_tools {
            return;
        }
        let Some(project) = &self.project else {
            self.status = "Open a project folder first.".into();
            cx.notify();
            return;
        };
        self.trusted = true;
        self.starting_tools = true;
        let root = project.root.clone();
        let generation = self.generation;
        if self.git.is_none() {
            self.git = Some(cx.new(|cx| crate::git_view::GitView::new(root.clone(), window, cx)));
        }
        if self.terminal.is_none() {
            self.restart_terminal(cx);
        }
        let settings = self.settings.clone();
        self.status = "Starting Phpactor…".into();
        cx.notify();
        let work = cx.background_spawn(async move {
            let php = settings
                .php_executable
                .or_else(|| std::env::var_os("STORM_PHP").map(Into::into))
                .unwrap_or_else(|| "php".into());
            let phpactor = settings
                .phpactor_executable
                .or_else(|| std::env::var_os("STORM_PHPACTOR").map(Into::into))
                .unwrap_or_else(|| "phpactor".into());
            storm_lsp::Client::start(&root, &php, &phpactor)
        });
        cx.spawn(async move |owner, cx| {
            let result = work.await;
            let _ = owner.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.starting_tools = false;
                match result {
                    Ok(client) => {
                        this.lsp = Some(client);
                        this.attach_completion(cx);
                        this.status = "Phpactor ready · Ctrl+Alt+Space for completion".into();
                    }
                    Err(error) => this.status = format!("Phpactor: {error:#}").into(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn restart_terminal(&mut self, cx: &mut Context<Self>) {
        if !self.trusted || self.starting_terminal {
            return;
        }
        let Some(project) = &self.project else {
            return;
        };
        let root = project.root.clone();
        let generation = self.generation;
        self.starting_terminal = true;
        self.terminal = None;
        let work = cx.background_spawn(async move {
            let shell = std::env::var_os("SHELL")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| "/bin/zsh".into());
            storm_terminal::Session::start(&root, &shell)
        });
        cx.spawn(async move |owner, cx| {
            let result = work.await;
            let _ = owner.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.starting_terminal = false;
                match result {
                    Ok(session) => {
                        this.terminal =
                            Some(cx.new(|cx| crate::terminal_view::TerminalView::new(session, cx)))
                    }
                    Err(error) => this.status = format!("Terminal: {error:#}").into(),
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
        if let Some(document) = &self.document {
            let doc = document.read(cx);
            let label = format!(
                "{}{}",
                doc.path.file_name().unwrap_or_default().to_string_lossy(),
                if doc.dirty(cx) { " ●" } else { "" }
            );
            return div()
                .size_full()
                .flex()
                .flex_col()
                .bg(cx.theme().background)
                .child(
                    div()
                        .h_10()
                        .px_4()
                        .flex()
                        .items_center()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(Label::new(label))
                        .child(div().flex_1())
                        .child(Self::command_button(
                            "complete-file",
                            "Complete",
                            CommandId::Complete,
                        ))
                        .child(Self::command_button(
                            "save-file",
                            "Save",
                            CommandId::SaveFile,
                        )),
                )
                .child(div().flex_1().min_h_0().child(document.clone()))
                .into_any_element();
        }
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
            .into_any_element()
    }

    fn bottom(&self, cx: &App) -> impl IntoElement + use<> {
        let content = match self.settings.bottom_panel {
            BottomPanel::Terminal => self.terminal.clone().map(IntoElement::into_any_element),
            BottomPanel::Git => self.git.clone().map(IntoElement::into_any_element),
        }
        .unwrap_or_else(|| {
            div()
                .p_6()
                .child(Label::new(if self.trusted {
                    "Starting tools…"
                } else {
                    "Trust this project to start its shell, Git and language server."
                }))
                .into_any_element()
        });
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
                    .child(Self::command_button(
                        "refresh-git",
                        "Refresh Git",
                        CommandId::RefreshGit,
                    ))
                    .child(Self::command_button(
                        "restart-terminal",
                        "Restart terminal",
                        CommandId::RestartTerminal,
                    ))
                    .child(div().flex_1())
                    .child(Self::command_button(
                        "hide-bottom",
                        "Hide panel",
                        CommandId::ToggleBottomPanel,
                    )),
            )
            .child(div().flex_1().min_h_0().child(content))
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
                    .child(Self::command_button(
                        "open-file",
                        "Open file…",
                        CommandId::OpenFile,
                    ))
                    .child(Self::command_button(
                        "start-tools",
                        if self.trusted {
                            "Restart Phpactor"
                        } else {
                            "Trust project & start tools"
                        },
                        CommandId::StartTools,
                    ))
                    .child(Label::new(
                        if self.lsp.as_ref().is_some_and(|client| client.is_alive()) {
                            "PHP ●"
                        } else {
                            "PHP ○"
                        },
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
