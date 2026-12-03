use crate::workspace::Workspace;
use anyhow::{Context as _, Result};
use gpui_kit::*;
use storm_core::{CommandId, Settings};

actions!(
    storm,
    [
        Complete,
        OpenFile,
        SaveFile,
        StartTools,
        RefreshGit,
        RestartTerminal,
        OpenProject,
        CommandPalette,
        ToggleSidebar,
        ToggleBottomPanel,
        ShowTerminal,
        ShowGit,
        ToggleTheme,
        Quit
    ]
);

pub fn action(command: CommandId) -> Box<dyn Action> {
    match command {
        CommandId::Complete => Box::new(Complete),
        CommandId::OpenFile => Box::new(OpenFile),
        CommandId::SaveFile => Box::new(SaveFile),
        CommandId::StartTools => Box::new(StartTools),
        CommandId::RefreshGit => Box::new(RefreshGit),
        CommandId::RestartTerminal => Box::new(RestartTerminal),
        CommandId::OpenProject => Box::new(OpenProject),
        CommandId::CommandPalette => Box::new(CommandPalette),
        CommandId::ToggleSidebar => Box::new(ToggleSidebar),
        CommandId::ToggleBottomPanel => Box::new(ToggleBottomPanel),
        CommandId::ShowTerminal => Box::new(ShowTerminal),
        CommandId::ShowGit => Box::new(ShowGit),
        CommandId::ToggleTheme => Box::new(ToggleTheme),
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
    let bindings = CommandId::ALL
        .into_iter()
        .map(|command| {
            KeyBinding::load(
                settings.shortcut(command),
                action(command),
                None,
                false,
                None,
                cx,
            )
            .with_context(|| format!("Invalid shortcut for {command:?}"))
        })
        .collect::<Result<Vec<_>>>()?;
    cx.bind_keys(bindings);
    Ok(())
}

pub fn register(workspace: &Entity<Workspace>, cx: &mut App) {
    // Global routing keeps commands available while Kit dialogs own focus.
    macro_rules! handle {
        ($action:ident, $command:ident) => {{
            let owner = workspace.downgrade();
            cx.on_action(move |_: &$action, cx| {
                if let Some(window) = cx.active_window() {
                    let owner = owner.clone();
                    // The dispatching window is still borrowed during this callback.
                    cx.defer(move |cx| {
                        let result = window.update(cx, |_, window, cx| {
                            owner.update(cx, |workspace, cx| {
                                workspace.dispatch(CommandId::$command, window, cx);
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
    handle!(Complete, Complete);
    handle!(OpenFile, OpenFile);
    handle!(SaveFile, SaveFile);
    handle!(StartTools, StartTools);
    handle!(RefreshGit, RefreshGit);
    handle!(RestartTerminal, RestartTerminal);
    handle!(OpenProject, OpenProject);
    handle!(CommandPalette, CommandPalette);
    handle!(ToggleSidebar, ToggleSidebar);
    handle!(ToggleBottomPanel, ToggleBottomPanel);
    handle!(ShowTerminal, ShowTerminal);
    handle!(ShowGit, ShowGit);
    handle!(ToggleTheme, ToggleTheme);
    handle!(Quit, Quit);
    cx.set_menus(vec![
        Menu {
            name: "storm.rs".into(),
            disabled: false,
            items: vec![
                MenuItem::action("Switch Theme", ToggleTheme),
                MenuItem::separator(),
                MenuItem::action("Quit storm.rs", Quit),
            ],
        },
        Menu {
            name: "File".into(),
            disabled: false,
            items: vec![
                MenuItem::action("Open Project…", OpenProject),
                MenuItem::action("Open File…", OpenFile),
                MenuItem::action("Save", SaveFile),
            ],
        },
        Menu {
            name: "View".into(),
            disabled: false,
            items: vec![
                MenuItem::action("Command Palette", CommandPalette),
                MenuItem::action("Project Sidebar", ToggleSidebar),
                MenuItem::action("Bottom Panel", ToggleBottomPanel),
                MenuItem::separator(),
                MenuItem::action("Terminal", ShowTerminal),
                MenuItem::action("Git", ShowGit),
            ],
        },
    ]);
}

pub fn dispatch(command: CommandId, window: &mut Window, cx: &mut App) {
    window.dispatch_action(action(command), cx);
}
