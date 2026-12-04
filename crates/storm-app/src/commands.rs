use crate::app_shell::AppShell;
use anyhow::{Context as _, Result};
use gpui_kit::*;
use storm_core::{CommandId, Settings};

actions!(
    storm,
    [
        GoToDefinition,
        FindReferences,
        NavigateBack,
        NavigateForward,
        SignatureHelp,
        DocumentSymbols,
        WorkspaceSymbols,
        RenameSymbol,
        CodeActions,
        ShowProblems,
        UndoWorkspaceEdit,
        StopLanguageServers,
        NewFile,
        RenameFile,
        CloseTab,
        SplitEditor,
        MergeEditors,
        SearchProject,
        OpenFileDialog,
        SaveAll,
        FindInFile,
        ReplaceInFile,
        Complete,
        OpenFile,
        SaveFile,
        StartTools,
        RefreshGit,
        RestartTerminal,
        PreviousTerminal,
        NextTerminal,
        CloseTerminal,
        NewTerminal,
        OpenProject,
        CloseProject,
        NextProject,
        PreviousProject,
        CommandPalette,
        ToggleSidebar,
        ToggleBottomPanel,
        ShowTerminal,
        ShowGit,
        ShowChanges,
        ToggleTheme,
        CheckUpdates,
        Quit
    ]
);

pub fn action(command: CommandId) -> Box<dyn Action> {
    match command {
        CommandId::GoToDefinition => Box::new(GoToDefinition),
        CommandId::FindReferences => Box::new(FindReferences),
        CommandId::NavigateBack => Box::new(NavigateBack),
        CommandId::NavigateForward => Box::new(NavigateForward),
        CommandId::SignatureHelp => Box::new(SignatureHelp),
        CommandId::DocumentSymbols => Box::new(DocumentSymbols),
        CommandId::WorkspaceSymbols => Box::new(WorkspaceSymbols),
        CommandId::RenameSymbol => Box::new(RenameSymbol),
        CommandId::CodeActions => Box::new(CodeActions),
        CommandId::ShowProblems => Box::new(ShowProblems),
        CommandId::UndoWorkspaceEdit => Box::new(UndoWorkspaceEdit),

        CommandId::NewFile => Box::new(NewFile),
        CommandId::RenameFile => Box::new(RenameFile),
        CommandId::CloseTab => Box::new(CloseTab),
        CommandId::SplitEditor => Box::new(SplitEditor),
        CommandId::MergeEditors => Box::new(MergeEditors),
        CommandId::SearchProject => Box::new(SearchProject),
        CommandId::OpenFileDialog => Box::new(OpenFileDialog),
        CommandId::SaveAll => Box::new(SaveAll),
        CommandId::FindInFile => Box::new(FindInFile),
        CommandId::ReplaceInFile => Box::new(ReplaceInFile),
        CommandId::Complete => Box::new(Complete),
        CommandId::OpenFile => Box::new(OpenFile),
        CommandId::SaveFile => Box::new(SaveFile),
        CommandId::StartTools => Box::new(StartTools),
        CommandId::StopLanguageServers => Box::new(StopLanguageServers),
        CommandId::RefreshGit => Box::new(RefreshGit),
        CommandId::RestartTerminal => Box::new(RestartTerminal),
        CommandId::PreviousTerminal => Box::new(PreviousTerminal),
        CommandId::NextTerminal => Box::new(NextTerminal),
        CommandId::CloseTerminal => Box::new(CloseTerminal),
        CommandId::NewTerminal => Box::new(NewTerminal),
        CommandId::OpenProject => Box::new(OpenProject),
        CommandId::CloseProject => Box::new(CloseProject),
        CommandId::NextProject => Box::new(NextProject),
        CommandId::PreviousProject => Box::new(PreviousProject),
        CommandId::CommandPalette => Box::new(CommandPalette),
        CommandId::ToggleSidebar => Box::new(ToggleSidebar),
        CommandId::ToggleBottomPanel => Box::new(ToggleBottomPanel),
        CommandId::ShowTerminal => Box::new(ShowTerminal),
        CommandId::ShowGit => Box::new(ShowGit),
        CommandId::ShowChanges => Box::new(ShowChanges),
        CommandId::ToggleTheme => Box::new(ToggleTheme),
        CommandId::CheckUpdates => Box::new(CheckUpdates),
        CommandId::Quit => Box::new(Quit),
    }
}

pub fn validate(settings: &Settings) -> Result<()> {
    settings.validate().map_err(anyhow::Error::msg)?;
    for command in CommandId::ALL {
        for stroke in settings.shortcut(command).split_whitespace() {
            Keystroke::parse_with_os(stroke, OperatingSystem::Mac)
                .with_context(|| format!("Invalid shortcut for {command:?}"))?;
        }
    }
    Ok(())
}

pub fn bind(settings: &Settings, cx: &mut App) -> Result<()> {
    validate(settings)?;
    let mut bindings = CommandId::ALL
        .into_iter()
        .map(|command| {
            KeyBinding::load(
                settings.shortcut(command),
                action(command),
                // Terminal programs own F2 and Ctrl+Alt+Space while focused.
                if matches!(
                    command,
                    CommandId::RenameFile
                        | CommandId::Complete
                        | CommandId::GoToDefinition
                        | CommandId::FindReferences
                        | CommandId::NavigateBack
                        | CommandId::NavigateForward
                        | CommandId::RenameSymbol
                ) {
                    Some(std::rc::Rc::new(KeyBindingContextPredicate::parse(
                        "!Terminal",
                    )?))
                } else {
                    None
                },
                false,
                None,
                cx,
            )
            .with_context(|| format!("Invalid shortcut for {command:?}"))
        })
        .collect::<Result<Vec<_>>>()?;
    // Kit binds Cmd+Shift+F to Replace in Input context. Project search owns it here.
    for command in [
        CommandId::SearchProject,
        CommandId::FindInFile,
        CommandId::ReplaceInFile,
        CommandId::GoToDefinition,
        CommandId::FindReferences,
        CommandId::NavigateBack,
        CommandId::NavigateForward,
        CommandId::SignatureHelp,
        CommandId::DocumentSymbols,
        CommandId::WorkspaceSymbols,
        CommandId::RenameSymbol,
        CommandId::CodeActions,
        CommandId::ShowProblems,
        CommandId::UndoWorkspaceEdit,
    ] {
        bindings.push(KeyBinding::load(
            settings.shortcut(command),
            action(command),
            Some(std::rc::Rc::new(KeyBindingContextPredicate::parse(
                "Input",
            )?)),
            false,
            None,
            cx,
        )?);
    }
    cx.bind_keys(bindings);
    Ok(())
}

pub fn register(workspace: &Entity<AppShell>, cx: &mut App) {
    // Global routing keeps commands available while Kit dialogs own focus.
    macro_rules! handle {
        ($action:ident, $command:ident) => {{
            let owner = workspace.downgrade();
            cx.on_action(move |_: &$action, cx| {
                if let Some(window) = cx.active_window() {
                    let target = owner.upgrade().and_then(|shell| shell.read(cx).active_id());
                    let owner = owner.clone();
                    // The dispatching window is still borrowed during this callback.
                    cx.defer(move |cx| {
                        let result = window.update(cx, |_, window, cx| {
                            owner.update(cx, |workspace, cx| {
                                workspace.dispatch(CommandId::$command, target, window, cx);
                            })
                        }).and_then(|result| result);
                        if let Err(error) = result {
                            tracing::warn!(%error, "Command target is no longer available");
                        }
                    });
                }
            });
        }};
    }
    handle!(GoToDefinition, GoToDefinition);
    handle!(FindReferences, FindReferences);
    handle!(NavigateBack, NavigateBack);
    handle!(NavigateForward, NavigateForward);
    handle!(SignatureHelp, SignatureHelp);
    handle!(DocumentSymbols, DocumentSymbols);
    handle!(WorkspaceSymbols, WorkspaceSymbols);
    handle!(RenameSymbol, RenameSymbol);
    handle!(CodeActions, CodeActions);
    handle!(ShowProblems, ShowProblems);
    handle!(UndoWorkspaceEdit, UndoWorkspaceEdit);
    handle!(NewFile, NewFile);
    handle!(RenameFile, RenameFile);
    handle!(CloseTab, CloseTab);
    handle!(SplitEditor, SplitEditor);
    handle!(MergeEditors, MergeEditors);
    handle!(SearchProject, SearchProject);
    handle!(OpenFileDialog, OpenFileDialog);
    handle!(SaveAll, SaveAll);
    handle!(FindInFile, FindInFile);
    handle!(ReplaceInFile, ReplaceInFile);
    handle!(Complete, Complete);
    handle!(OpenFile, OpenFile);
    handle!(SaveFile, SaveFile);
    handle!(StartTools, StartTools);
    handle!(StopLanguageServers, StopLanguageServers);
    handle!(RefreshGit, RefreshGit);
    handle!(RestartTerminal, RestartTerminal);
    handle!(PreviousTerminal, PreviousTerminal);
    handle!(NextTerminal, NextTerminal);
    handle!(CloseTerminal, CloseTerminal);
    handle!(NewTerminal, NewTerminal);
    handle!(OpenProject, OpenProject);
    handle!(CloseProject, CloseProject);
    handle!(NextProject, NextProject);
    handle!(PreviousProject, PreviousProject);
    handle!(CommandPalette, CommandPalette);
    handle!(ToggleSidebar, ToggleSidebar);
    handle!(ToggleBottomPanel, ToggleBottomPanel);
    handle!(ShowTerminal, ShowTerminal);
    handle!(ShowGit, ShowGit);
    handle!(ShowChanges, ShowChanges);
    handle!(ToggleTheme, ToggleTheme);
    handle!(CheckUpdates, CheckUpdates);
    handle!(Quit, Quit);
    update_menus(false, cx);
}

pub fn update_menus(has_project: bool, cx: &mut App) {
    let mut menus = vec![
        Menu {
            name: "storm.rs".into(),
            disabled: false,
            items: vec![
                MenuItem::action("Check for updates…", CheckUpdates),
                MenuItem::action("Switch Theme", ToggleTheme),
                MenuItem::separator(),
                MenuItem::action("Quit storm.rs", Quit),
            ],
        },
        Menu {
            name: "Code".into(),
            disabled: false,
            items: vec![
                MenuItem::action("Go to definition", GoToDefinition),
                MenuItem::action("Find references", FindReferences),
                MenuItem::action("Navigate back", NavigateBack),
                MenuItem::action("Navigate forward", NavigateForward),
                MenuItem::action("Show signature help", SignatureHelp),
                MenuItem::action("Document symbols", DocumentSymbols),
                MenuItem::action("Workspace symbols", WorkspaceSymbols),
                MenuItem::action("Rename symbol…", RenameSymbol),
                MenuItem::action("Code actions…", CodeActions),
                MenuItem::action("Show diagnostics", ShowProblems),
                MenuItem::action("Undo workspace edit", UndoWorkspaceEdit),
            ],
        },
        Menu {
            name: "File".into(),
            disabled: false,
            items: vec![
                MenuItem::action("Open Project…", OpenProject),
                MenuItem::action("Close Project", CloseProject),
                MenuItem::action("Open File…", OpenFile),
                MenuItem::action("Save", SaveFile),
                MenuItem::action("New file…", NewFile),
                MenuItem::action("Rename current file…", RenameFile),
                MenuItem::action("Close current tab", CloseTab),
                MenuItem::action("Search in project", SearchProject),
                MenuItem::action("Open file by path…", OpenFileDialog),
                MenuItem::action("Save all documents", SaveAll),
            ],
        },
        Menu {
            name: "View".into(),
            disabled: false,
            items: vec![
                MenuItem::action("Command Palette", CommandPalette),
                MenuItem::action("Next Project", NextProject),
                MenuItem::action("Previous Project", PreviousProject),
                MenuItem::action("Project Sidebar", ToggleSidebar),
                MenuItem::action("Bottom Panel", ToggleBottomPanel),
                MenuItem::action("Split editor / move tab", SplitEditor),
                MenuItem::action("Merge editors", MergeEditors),
                MenuItem::separator(),
                MenuItem::action("Terminal", ShowTerminal),
                MenuItem::action("New terminal", NewTerminal),
                MenuItem::action("Close terminal", CloseTerminal),
                MenuItem::action("Restart terminal", RestartTerminal),
                MenuItem::action("Next terminal", NextTerminal),
                MenuItem::action("Previous terminal", PreviousTerminal),
                MenuItem::action("Git", ShowGit),
                MenuItem::action("Working changes", ShowChanges),
            ],
        },
    ];
    for menu in &mut menus {
        for item in &mut menu.items {
            if let MenuItem::Action {
                action, disabled, ..
            } = item
            {
                *disabled = !has_project
                    && !(action.as_any().is::<OpenProject>()
                        || action.as_any().is::<ToggleTheme>()
                        || action.as_any().is::<CommandPalette>()
                        || action.as_any().is::<CheckUpdates>()
                        || action.as_any().is::<Quit>());
            }
        }
    }
    cx.set_menus(menus);
}

pub fn dispatch(command: CommandId, window: &mut Window, cx: &mut App) {
    window.dispatch_action(action(command), cx);
}
