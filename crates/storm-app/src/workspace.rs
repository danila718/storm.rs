mod documents;
mod git;
mod language;
mod navigation;
mod project_tree;
mod project_ui;
pub(crate) use project_tree::file_icon;

use crate::commands;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable, ThemeMode, WindowExt,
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
    tabs: Vec<documents::Tab>,
    active: [Option<Entity<storm_editor::Document>>; 2],
    active_group: usize,
    split: bool,
    split_sizes: Option<[f32; 2]>,
    session_store: storm_project::SessionStore,
    session_writer: storm_project::SessionWriter,
    session_revision: u64,
    recovery_task: Option<Task<()>>,
    recovery_error: bool,
    restoring: bool,
    closing: bool,
    scanning: bool,
    disk_revision: u64,
    git_mutating: bool,
    git_subscription: Option<Subscription>,
    index: std::sync::Arc<storm_project::FileIndex>,
    watcher: Option<storm_project::ProjectWatcher>,
    expanded: std::collections::BTreeSet<std::path::PathBuf>,
    tree_scroll: UniformListScrollHandle,
    search_input: Entity<component::input::InputState>,
    search_subscription: Option<Subscription>,
    search_mode: bool,
    search_results: storm_project::SearchResults,
    search_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    search_task: Option<Task<()>>,
    search_revision: u64,
    path_input: Entity<component::input::InputState>,
    terminal: Option<Entity<crate::terminal_panel::TerminalPanel>>,
    git: Option<Entity<crate::git_view::GitView>>,
    git_preview: Option<Entity<crate::git_view::GitPreview>>,
    git_changes: Option<Entity<crate::git_view::GitChanges>>,
    git_preview_open: bool,
    git_preview_active: bool,
    lsp: Option<storm_lsp::Hub>,
    language_poll: Option<Task<()>>,
    language_generation: u64,
    navigation: navigation::Navigation,
    workspace_undo: Option<storm_lsp::EditPlan>,
    generation: u64,
    trusted: bool,
    saving: bool,
    starting_tools: bool,
    settings: Settings,
    writer: SettingsWriter,
    project: Option<ProjectContext>,
    focus: FocusHandle,
    row_layout: Entity<ResizableState>,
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
        session_store: storm_project::SessionStore,
        session_writer: storm_project::SessionWriter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        focus.focus(window, cx);
        let mut workspace = Self {
            document: None,
            tabs: Vec::new(),
            active: [None, None],
            active_group: 0,
            split: false,
            split_sizes: None,
            session_store,
            session_writer,
            session_revision: 0,
            recovery_task: None,
            recovery_error: false,
            restoring: false,
            closing: false,
            scanning: false,
            disk_revision: 0,
            git_mutating: false,
            git_subscription: None,
            index: Default::default(),
            watcher: None,
            expanded: Default::default(),
            tree_scroll: UniformListScrollHandle::new(),
            search_input: cx.new(|cx| {
                component::input::InputState::new(window, cx)
                    .placeholder("Find text (case sensitive)…")
            }),
            search_subscription: None,
            search_mode: false,
            search_results: Default::default(),
            search_cancel: Default::default(),
            search_task: None,
            search_revision: 0,
            path_input: cx.new(|cx| {
                component::input::InputState::new(window, cx)
                    .placeholder("Path relative to project root")
            }),
            terminal: None,
            git: None,
            git_preview: None,
            git_changes: None,
            git_preview_open: false,
            git_preview_active: false,
            lsp: None,
            language_poll: None,
            language_generation: 0,
            navigation: Default::default(),
            workspace_undo: None,
            generation: 0,
            trusted: false,
            saving: false,
            starting_tools: false,
            settings,
            writer,
            project,
            focus,
            row_layout: cx.new(|_| ResizableState::default()),
            palette: cx.new(|cx| CommandState::new(window, cx)),
            opening_project: false,
            save_revision: 0,
            status: "Ready".into(),
        };
        workspace.search_subscription = Some(cx.subscribe_in(
            &workspace.search_input,
            window,
            |this, _, event: &component::input::InputEvent, window, cx| {
                if matches!(event, component::input::InputEvent::Change) {
                    this.run_search(window, cx);
                }
            },
        ));
        workspace.start_project(window, cx);
        workspace.persist(cx);
        workspace
    }

    pub fn apply_theme(settings: &Settings, cx: &mut App) {
        let mode = match settings.theme {
            ThemePreference::Dark => ThemeMode::Dark,
            ThemePreference::Light => ThemeMode::Light,
        };
        crate::theme::apply(mode, cx);
    }

    pub fn dispatch(&mut self, command: CommandId, window: &mut Window, cx: &mut Context<Self>) {
        let panel_command = matches!(
            command,
            CommandId::ToggleSidebar
                | CommandId::ToggleBottomPanel
                | CommandId::ShowTerminal
                | CommandId::ShowGit
                | CommandId::ShowChanges
        );
        if self.closing || (self.restoring || self.git_mutating) && !panel_command {
            return;
        }
        match command {
            CommandId::GoToDefinition
            | CommandId::FindReferences
            | CommandId::NavigateBack
            | CommandId::NavigateForward => {
                self.navigation_command(command, window, cx);
                return;
            }
            CommandId::SignatureHelp => {
                self.language_command(command, window, cx);
                return;
            }
            CommandId::DocumentSymbols => {
                self.language_command(command, window, cx);
                return;
            }
            CommandId::WorkspaceSymbols => {
                self.language_command(command, window, cx);
                return;
            }
            CommandId::RenameSymbol => {
                self.language_command(command, window, cx);
                return;
            }
            CommandId::CodeActions => {
                self.language_command(command, window, cx);
                return;
            }
            CommandId::ShowProblems => {
                self.language_command(command, window, cx);
                return;
            }
            CommandId::UndoWorkspaceEdit => {
                self.language_command(command, window, cx);
                return;
            }
            CommandId::FindInFile | CommandId::ReplaceInFile => {
                if let Some(document) = &self.document {
                    document.update(cx, |doc, cx| doc.focus(window, cx));
                    document.read(cx).buffer.clone().update(cx, |state, cx| {
                        state.open_search(command == CommandId::ReplaceInFile, cx)
                    });
                }
                return;
            }
            CommandId::NewFile => {
                self.path_dialog(false, window, cx);
                return;
            }
            CommandId::RenameFile => {
                self.path_dialog(true, window, cx);
                return;
            }
            CommandId::CloseTab => {
                self.close_tab(window, cx);
                return;
            }
            CommandId::SplitEditor => {
                self.move_to_group(window, cx);
                return;
            }
            CommandId::MergeEditors => {
                self.merge_editors(window, cx);
                return;
            }
            CommandId::SearchProject => {
                self.settings.sidebar_changes = false;
                self.search_mode = true;
                self.settings.sidebar_visible = true;
                self.search_input
                    .update(cx, |input, cx| input.focus(window, cx));
                self.run_search(window, cx);
                cx.notify();
                return;
            }
            CommandId::OpenFileDialog => {
                self.open_file(window, cx);
                return;
            }
            CommandId::SaveAll => {
                self.save_all(window, cx);
                return;
            }
            CommandId::Complete => {
                if let Some(document) = &self.document {
                    let buffer = document.read(cx).buffer.clone();
                    buffer.update(cx, |editor, cx| editor.show_completions(window, cx));
                }
                return;
            }
            CommandId::OpenFile => {
                self.quick_open(window, cx);
                return;
            }
            CommandId::SaveFile => {
                self.save_file(window, cx);
                return;
            }
            CommandId::StopLanguageServers => {
                self.stop_language_servers(cx);
                return;
            }
            CommandId::StartTools => {
                self.start_tools(window, cx);
                return;
            }
            CommandId::RestartTerminal => {
                if let Some(terminal) = &self.terminal {
                    terminal.update(cx, |panel, cx| panel.close_active(true, window, cx));
                }
                return;
            }
            CommandId::NewTerminal
            | CommandId::CloseTerminal
            | CommandId::NextTerminal
            | CommandId::PreviousTerminal => {
                if let Some(terminal) = &self.terminal {
                    terminal.update(cx, |panel, cx| match command {
                        CommandId::NewTerminal => panel.new_session(window, cx),
                        CommandId::CloseTerminal => panel.close_active(false, window, cx),
                        CommandId::NextTerminal => panel.cycle(1, window, cx),
                        _ => panel.cycle(-1, window, cx),
                    });
                    self.settings.bottom_panel = BottomPanel::Terminal;
                    self.settings.bottom_visible = true;
                    self.persist(cx);
                } else {
                    self.status = "Trust this project and start tools to open a terminal.".into();
                }
                cx.notify();
                return;
            }
            CommandId::RefreshGit => {
                if let Some(git) = &self.git {
                    git.update(cx, |git, cx| git.refresh(window, cx));
                }
                return;
            }
            CommandId::OpenProject => {
                self.open_project(window, cx);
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
                self.settings.sidebar_visible =
                    !self.settings.sidebar_visible || self.settings.sidebar_changes;
                self.settings.sidebar_changes = false;
            }
            CommandId::ShowChanges => {
                self.settings.sidebar_visible = true;
                self.settings.sidebar_changes = true;
                self.search_mode = false;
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
                self.settings.bottom_height = self.settings.bottom_height.max(340);
                self.row_layout.update(cx, |state, cx| {
                    state.resize_panel(1, px(f32::from(self.settings.bottom_height)), window, cx)
                });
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

    fn open_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening_project || self.saving || self.git_mutating {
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
        cx.spawn_in(window, async move |owner, cx| {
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
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    this.opening_project = false;
                    match result {
                        Ok(Some(project)) => {
                            this.switch_project(project, window, cx);
                        }
                        Ok(None) => this.status = "Ready".into(),
                        Err(error) => {
                            tracing::error!(%error, "Cannot open project");
                            this.status = format!("Cannot open project: {error:#}").into();
                        }
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }

    pub fn can_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.closing {
            return false;
        }
        if self.recovery_error && self.tabs.is_empty() {
            return true;
        }
        if self.saving || self.restoring || self.recovery_error || self.git_mutating {
            self.status =
                "Finish the current operation or resolve the recovery error before closing.".into();
            cx.notify();
            return false;
        }
        let Some(session) = self.session(cx) else {
            return true;
        };
        self.recovery_task = None;
        self.closing = true;
        for tab in &self.tabs {
            tab.document
                .read(cx)
                .buffer
                .clone()
                .update(cx, |state, cx| state.set_readonly(true, cx));
        }
        let receipt = self.session_writer.save(session);
        cx.spawn(async move |owner, cx| {
            let result = receipt.recv().await;
            let _ = owner.update(cx, |this, cx| match result {
                Ok(Ok(())) => cx.quit(),
                result => {
                    this.closing = false;
                    for tab in &this.tabs {
                        tab.document
                            .read(cx)
                            .buffer
                            .clone()
                            .update(cx, |state, cx| state.set_readonly(false, cx));
                    }
                    this.status = format!("Cannot save recovery: {result:?}").into();
                    cx.notify();
                }
            });
        })
        .detach();
        false
    }

    fn open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open file in project".into()),
        });
        cx.spawn_in(window, async move |owner, cx| {
            if let Ok(Ok(Some(paths))) = selection.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = cx.update(|window, cx| {
                    owner.update(cx, |this, cx| this.open_path(path, None, window, cx))
                });
            }
        })
        .detach();
    }

    fn save_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(document) = self.document.clone() {
            self.save_documents(vec![document], window, cx);
        }
    }

    fn attach_completion(&self, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            if let Some(client) = &self.lsp {
                let document = &tab.document;
                document.update(cx, |doc, cx| {
                    if client
                        .servers
                        .iter()
                        .any(|server| storm_lsp::Hub::accepts(server, &doc.path))
                    {
                        let provider = std::rc::Rc::new(crate::completion::LanguageCompletion {
                            buffer: doc.buffer.downgrade(),
                            client: client.clone(),
                            id: doc.id,
                            path: doc.path.clone(),
                            version: doc.version.clone(),
                        });
                        doc.completions(provider.clone(), cx);
                        doc.buffer.update(cx, |state, _| {
                            state.lsp_mut().hover_provider = Some(provider)
                        });
                    }
                });
            }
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
        let root = project.root.clone();
        self.stop_language_servers(cx);
        self.trusted = true;
        self.starting_tools = true;
        let language_generation = self.language_generation;
        let generation = self.generation;
        if self.git.is_none() {
            let git = cx.new(|cx| crate::git_view::GitView::new(root.clone(), window, cx));
            self.git_subscription = Some(cx.subscribe_in(
                &git,
                window,
                |this, git, event, window, cx| this.git_event(git.clone(), event, window, cx),
            ));
            self.git_preview = Some(cx.new(|cx| crate::git_view::GitPreview::new(git.clone(), cx)));
            self.git_changes = Some(cx.new(|cx| crate::git_view::GitChanges::new(git.clone(), cx)));
            self.git = Some(git);
        }
        if self.terminal.is_none() {
            self.terminal = Some(
                cx.new(|cx| crate::terminal_panel::TerminalPanel::new(root.clone(), window, cx)),
            );
        }
        let settings = self.settings.clone();
        let open_files: Vec<_> = self
            .tabs
            .iter()
            .map(|tab| tab.document.read(cx).path.clone())
            .collect();
        self.status = "Starting language servers…".into();
        cx.notify();
        let work = cx.background_spawn(async move {
            let profiles = storm_lsp::Profile::detect(&root, &open_files);
            let tools = storm_lsp::Tools::from_settings(&settings);
            storm_lsp::Hub::start_profiles(&root, &profiles, &tools)
        });
        cx.spawn(async move |owner, cx| {
            let result = work.await;
            let _ = owner.update(cx, |this, cx| {
                if generation != this.generation || language_generation != this.language_generation
                {
                    return;
                }
                this.starting_tools = false;
                this.status = result.summary().into();
                this.lsp = Some(result);
                this.attach_completion(cx);
                this.poll_language(cx);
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

    fn tool_window_button(&self, command: CommandId, cx: &mut Context<Self>) -> Button {
        let (id, label, icon, active, description) = match command {
            CommandId::ToggleSidebar => (
                "tool-project",
                "Project",
                IconName::FolderTree,
                self.settings.sidebar_visible
                    && !self.search_mode
                    && !self.settings.sidebar_changes,
                "project tree",
            ),
            CommandId::ShowChanges => (
                "tool-changes",
                "Changes",
                IconName::GitPullRequest,
                self.settings.sidebar_visible && self.settings.sidebar_changes,
                "working changes",
            ),
            CommandId::ShowTerminal => (
                "tool-terminal",
                "Terminal",
                IconName::SquareTerminal,
                self.settings.bottom_visible && self.settings.bottom_panel == BottomPanel::Terminal,
                "terminal",
            ),
            CommandId::ShowGit => (
                "tool-git",
                "Git",
                IconName::GitBranch,
                self.settings.bottom_visible && self.settings.bottom_panel == BottomPanel::Git,
                "Git panel",
            ),
            _ => unreachable!("Only tool-window commands belong in the window bar"),
        };
        Button::new(id)
            .ghost()
            .small()
            .flex_shrink_0()
            .icon(Icon::new(icon).size_4().text_color(if active {
                cx.theme().primary
            } else {
                cx.theme().muted_foreground
            }))
            .label(label)
            .accessibility_label(label)
            .selected(active)
            .disabled(self.closing)
            .tooltip(format!(
                "{} {description} · {}",
                if active { "Hide" } else { "Show" },
                self.settings.shortcut(command)
            ))
            .on_click(cx.listener(move |this, _, window, cx| {
                if command == CommandId::ShowChanges
                    && this.settings.sidebar_changes
                    && this.settings.sidebar_visible
                {
                    this.settings.sidebar_visible = false;
                    this.persist(cx);
                    cx.notify();
                    return;
                }
                if command == CommandId::ToggleSidebar
                    && (this.search_mode || this.settings.sidebar_changes)
                {
                    this.settings.sidebar_changes = false;
                    this.search_mode = false;
                    this.settings.sidebar_visible = true;
                    this.persist(cx);
                    cx.notify();
                    return;
                }
                let selected = match command {
                    CommandId::ShowTerminal => Some(BottomPanel::Terminal),
                    CommandId::ShowGit => Some(BottomPanel::Git),
                    _ => None,
                };
                if selected.is_some_and(|panel| {
                    this.settings.bottom_visible && this.settings.bottom_panel == panel
                }) {
                    this.dispatch(CommandId::ToggleBottomPanel, window, cx);
                    this.focus.focus(window, cx);
                } else {
                    this.dispatch(command, window, cx);
                }
            }))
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
                    .bg(cx.theme().tab_bar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("terminal-tab")
                            .ghost()
                            .small()
                            .label("Terminal")
                            .icon(IconName::SquareTerminal)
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
                            .icon(IconName::GitBranch)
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Keep only enough room for the editor; panel limits follow the window,
        // including when restoring large saved sizes on a smaller display.
        let editor_width = px(if self.split { 480. } else { 240. });
        let sidebar_max = (window.viewport_size().width - editor_width).max(px(180.));
        let bottom_max =
            (window.viewport_size().height - window.rem_size() * 5. - px(120.)).max(px(120.));
        let sidebar = self.project_sidebar(cx);
        let editor = self.editor_groups(cx);
        let bottom = self.bottom(cx);
        let top = h_resizable("workspace-columns")
            .on_resize(cx.listener(|this, state: &Entity<ResizableState>, _, cx| {
                if let Some(width) = state.read(cx).sizes().first() {
                    let width = f32::from(*width).round().clamp(180., f32::from(u16::MAX)) as u16;
                    if width != this.settings.sidebar_width {
                        this.settings.sidebar_width = width;
                        this.persist(cx);
                    }
                }
            }))
            .child(
                resizable_panel()
                    .visible(self.settings.sidebar_visible)
                    .size(px(f32::from(self.settings.sidebar_width)).min(sidebar_max))
                    .size_range(px(180.)..sidebar_max)
                    .fixed()
                    .child(sidebar),
            )
            .child(
                resizable_panel()
                    .size_range(editor_width..Pixels::MAX)
                    .child(editor),
            );
        let layout = v_resizable("workspace-rows")
            .with_state(&self.row_layout)
            .on_resize(cx.listener(|this, state: &Entity<ResizableState>, _, cx| {
                if let Some(height) = state.read(cx).sizes().get(1) {
                    let height = f32::from(*height).round().clamp(120., f32::from(u16::MAX)) as u16;
                    if height != this.settings.bottom_height {
                        this.settings.bottom_height = height;
                        this.persist(cx);
                    }
                }
            }))
            .child(
                resizable_panel()
                    .size_range(px(120.)..Pixels::MAX)
                    .child(top),
            )
            .child(
                resizable_panel()
                    .visible(self.settings.bottom_visible)
                    .size(px(f32::from(self.settings.bottom_height)).min(bottom_max))
                    .size_range(px(120.)..bottom_max)
                    .fixed()
                    .child(bottom),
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
                    .bg(cx.theme().title_bar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Self::command_button("navigate-back", "", CommandId::NavigateBack)
                            .icon(IconName::ArrowLeft)
                            .accessibility_label("Navigate back")
                            .tooltip(format!(
                                "Navigate back · {}",
                                self.settings.shortcut(CommandId::NavigateBack)
                            ))
                            .disabled(!self.navigation.can_back()),
                    )
                    .child(
                        Self::command_button("navigate-forward", "", CommandId::NavigateForward)
                            .icon(IconName::ArrowRight)
                            .accessibility_label("Navigate forward")
                            .tooltip(format!(
                                "Navigate forward · {}",
                                self.settings.shortcut(CommandId::NavigateForward)
                            ))
                            .disabled(!self.navigation.can_forward()),
                    )
                    .child(
                        Self::command_button(
                            "open-project",
                            "Open project…",
                            CommandId::OpenProject,
                        )
                        .icon(IconName::FolderOpen)
                        .tooltip(format!(
                            "Open project folder · {}",
                            self.settings.shortcut(CommandId::OpenProject)
                        )),
                    )
                    .child(Self::command_button(
                        "open-file",
                        "Open file…",
                        CommandId::OpenFile,
                    ))
                    .child(Self::command_button(
                        "start-tools",
                        if self.trusted {
                            "Restart language servers"
                        } else {
                            "Trust project & start tools"
                        },
                        CommandId::StartTools,
                    ))
                    .child(Label::new(
                        self.lsp
                            .as_ref()
                            .map(|hub| {
                                hub.servers
                                    .iter()
                                    .map(|server| {
                                        format!(
                                            "{} {}",
                                            server.name,
                                            if server.client.is_alive() {
                                                "●"
                                            } else {
                                                "○"
                                            }
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                    .join(" · ")
                            })
                            .unwrap_or_else(|| "LSP ○".into()),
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
                    .h_9()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .text_xs()
                    .bg(cx.theme().status_bar)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(self.tool_window_button(CommandId::ToggleSidebar, cx))
                    .child(self.tool_window_button(CommandId::ShowChanges, cx))
                    .child(self.tool_window_button(CommandId::ShowTerminal, cx))
                    .child(self.tool_window_button(CommandId::ShowGit, cx))
                    .child(
                        div()
                            .w_px()
                            .h_4()
                            .mx_2()
                            .flex_shrink_0()
                            .bg(cx.theme().border),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(Label::new(self.status.clone())),
                    )
                    .child(Label::new(concat!(
                        "storm.rs  ·  ",
                        env!("CARGO_PKG_VERSION")
                    ))),
            )
    }
}
