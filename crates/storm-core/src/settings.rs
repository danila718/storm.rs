use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    Light,
    #[default]
    Dark,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BottomPanel {
    #[default]
    Terminal,
    Git,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandId {
    StopLanguageServers,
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
    NewTerminal,
    CloseTerminal,
    NextTerminal,
    PreviousTerminal,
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
    Quit,
}

impl CommandId {
    pub const ALL: [Self; 45] = [
        Self::StopLanguageServers,
        Self::GoToDefinition,
        Self::FindReferences,
        Self::NavigateBack,
        Self::NavigateForward,
        Self::SignatureHelp,
        Self::DocumentSymbols,
        Self::WorkspaceSymbols,
        Self::RenameSymbol,
        Self::CodeActions,
        Self::ShowProblems,
        Self::UndoWorkspaceEdit,
        Self::NewFile,
        Self::RenameFile,
        Self::CloseTab,
        Self::SplitEditor,
        Self::MergeEditors,
        Self::SearchProject,
        Self::OpenFileDialog,
        Self::SaveAll,
        Self::FindInFile,
        Self::ReplaceInFile,
        Self::Complete,
        Self::OpenFile,
        Self::SaveFile,
        Self::StartTools,
        Self::RefreshGit,
        Self::RestartTerminal,
        Self::NewTerminal,
        Self::CloseTerminal,
        Self::NextTerminal,
        Self::PreviousTerminal,
        Self::OpenProject,
        Self::CloseProject,
        Self::NextProject,
        Self::PreviousProject,
        Self::CommandPalette,
        Self::ToggleSidebar,
        Self::ToggleBottomPanel,
        Self::ShowTerminal,
        Self::ShowGit,
        Self::ShowChanges,
        Self::ToggleTheme,
        Self::CheckUpdates,
        Self::Quit,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::GoToDefinition => "Go to definition",
            Self::FindReferences => "Find references",
            Self::NavigateBack => "Navigate back",
            Self::NavigateForward => "Navigate forward",
            Self::SignatureHelp => "Show signature help",
            Self::DocumentSymbols => "Document symbols",
            Self::WorkspaceSymbols => "Workspace symbols",
            Self::RenameSymbol => "Rename symbol…",
            Self::CodeActions => "Code actions…",
            Self::ShowProblems => "Show diagnostics",
            Self::UndoWorkspaceEdit => "Undo workspace edit",

            Self::NewFile => "New file…",
            Self::RenameFile => "Rename current file…",
            Self::CloseTab => "Close current tab",
            Self::SplitEditor => "Move document to other group",
            Self::MergeEditors => "Merge editors",
            Self::SearchProject => "Search in project",
            Self::OpenFileDialog => "Open file by path…",
            Self::SaveAll => "Save all documents",
            Self::FindInFile => "Find in current file",
            Self::ReplaceInFile => "Replace in current file",
            Self::Complete => "Complete code",
            Self::OpenFile => "Quick open file…",
            Self::SaveFile => "Save file",
            Self::StartTools => "Trust project and start tools",
            Self::StopLanguageServers => "Stop language servers",
            Self::RefreshGit => "Refresh Git",
            Self::RestartTerminal => "Restart terminal",
            Self::NewTerminal => "New terminal",
            Self::CloseTerminal => "Close terminal",
            Self::NextTerminal => "Next terminal",
            Self::PreviousTerminal => "Previous terminal",
            Self::OpenProject => "Open project…",
            Self::CloseProject => "Close project",
            Self::NextProject => "Next project",
            Self::PreviousProject => "Previous project",
            Self::CommandPalette => "Command palette",
            Self::ToggleSidebar => "Toggle project sidebar",
            Self::ToggleBottomPanel => "Toggle bottom panel",
            Self::ShowTerminal => "Show terminal",
            Self::ShowGit => "Show Git",
            Self::ShowChanges => "Show working changes",
            Self::ToggleTheme => "Switch light / dark theme",
            Self::CheckUpdates => "Check for updates…",
            Self::Quit => "Quit storm.rs",
        }
    }

    pub fn default_shortcut(self) -> &'static str {
        match self {
            Self::GoToDefinition => "f12",
            Self::FindReferences => "shift-f12",
            Self::NavigateBack => "cmd-alt-left",
            Self::NavigateForward => "cmd-alt-right",
            Self::SignatureHelp => "cmd-shift-space",
            Self::DocumentSymbols => "cmd-shift-.",
            Self::WorkspaceSymbols => "cmd-t",
            Self::RenameSymbol => "shift-f2",
            Self::CodeActions => "cmd-.",
            Self::ShowProblems => "cmd-shift-m",
            Self::UndoWorkspaceEdit => "cmd-alt-z",

            Self::NewFile => "cmd-n",
            Self::RenameFile => "f2",
            Self::CloseTab => "cmd-w",
            Self::SplitEditor => "cmd-alt-2",
            Self::MergeEditors => "cmd-alt-1",
            Self::SearchProject => "cmd-shift-f",
            Self::OpenFileDialog => "cmd-shift-o",
            Self::SaveAll => "cmd-alt-s",
            Self::FindInFile => "cmd-f",
            Self::ReplaceInFile => "cmd-alt-f",
            Self::Complete => "ctrl-alt-space",
            Self::OpenFile => "cmd-p",
            Self::SaveFile => "cmd-s",
            Self::StartTools => "cmd-alt-r",
            Self::StopLanguageServers => "cmd-alt-shift-r",
            Self::RefreshGit => "cmd-alt-g",
            Self::RestartTerminal => "cmd-alt-backspace",
            Self::NewTerminal => "cmd-shift-t",
            Self::CloseTerminal => "cmd-shift-w",
            Self::NextTerminal => "cmd-alt-]",
            Self::PreviousTerminal => "cmd-alt-[",
            Self::OpenProject => "cmd-o",
            Self::CloseProject => "cmd-ctrl-w",
            Self::NextProject => "cmd-ctrl-]",
            Self::PreviousProject => "cmd-ctrl-[",
            Self::CommandPalette => "cmd-shift-p",
            Self::ToggleSidebar => "cmd-b",
            Self::ToggleBottomPanel => "cmd-j",
            Self::ShowTerminal => "ctrl-`",
            Self::ShowGit => "cmd-shift-g",
            Self::ShowChanges => "cmd-alt-0",
            Self::ToggleTheme => "cmd-alt-t",
            Self::CheckUpdates => "cmd-alt-u",
            Self::Quit => "cmd-q",
        }
    }
}

/// Additive settings default individually; incompatible schemas fail without overwriting the file.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub automatic_update_checks: bool,
    pub preview_updates: bool,
    pub rust_analyzer_executable: Option<std::path::PathBuf>,
    pub php_executable: Option<std::path::PathBuf>,
    pub laravel_lsp_executable: Option<std::path::PathBuf>,
    pub phpactor_executable: Option<std::path::PathBuf>,
    pub schema_version: u32,
    pub theme: ThemePreference,
    pub font_size: u16,
    pub sidebar_visible: bool,
    pub sidebar_changes: bool,
    pub sidebar_width: u16,
    pub bottom_visible: bool,
    pub bottom_height: u16,
    pub bottom_panel: BottomPanel,
    pub keybindings: BTreeMap<CommandId, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            automatic_update_checks: true,
            preview_updates: false,
            rust_analyzer_executable: None,
            php_executable: None,
            phpactor_executable: None,
            laravel_lsp_executable: None,
            schema_version: 1,
            theme: ThemePreference::Dark,
            font_size: 14,
            sidebar_visible: true,
            sidebar_changes: false,
            sidebar_width: 250,
            bottom_visible: true,
            bottom_height: 210,
            bottom_panel: BottomPanel::Terminal,
            keybindings: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn panels(&self) -> PanelSettings {
        PanelSettings {
            sidebar_visible: self.sidebar_visible,
            sidebar_changes: self.sidebar_changes,
            sidebar_width: self.sidebar_width,
            bottom_visible: self.bottom_visible,
            bottom_height: self.bottom_height,
            bottom_panel: self.bottom_panel,
        }
    }

    pub fn apply_panels(&mut self, panels: &PanelSettings) {
        self.sidebar_visible = panels.sidebar_visible;
        self.sidebar_changes = panels.sidebar_changes;
        self.sidebar_width = panels.sidebar_width;
        self.bottom_visible = panels.bottom_visible;
        self.bottom_height = panels.bottom_height;
        self.bottom_panel = panels.bottom_panel;
    }

    pub fn shortcut(&self, command: CommandId) -> &str {
        self.keybindings
            .get(&command)
            .map(String::as_str)
            .unwrap_or_else(|| command.default_shortcut())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1 {
            return Err(format!(
                "Unsupported settings schema: {}",
                self.schema_version
            ));
        }
        for (name, value, min, max) in [
            ("font_size", self.font_size, 10, 28),
            ("sidebar_width", self.sidebar_width, 180, u16::MAX),
            ("bottom_height", self.bottom_height, 120, u16::MAX),
        ] {
            if !(min..=max).contains(&value) {
                return Err(format!("{name} must be between {min} and {max}"));
            }
        }
        let mut shortcuts = BTreeSet::new();
        for command in CommandId::ALL {
            let shortcut = self.shortcut(command);
            if shortcut.trim().is_empty() || !shortcuts.insert(shortcut) {
                return Err(format!("Empty or duplicate shortcut for {command:?}"));
            }
        }
        Ok(())
    }
}

/// Per-project layout; legacy Settings fields are defaults for new projects.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSettings {
    pub sidebar_visible: bool,
    pub sidebar_changes: bool,
    pub sidebar_width: u16,
    pub bottom_visible: bool,
    pub bottom_height: u16,
    pub bottom_panel: BottomPanel,
}
impl PanelSettings {
    pub fn validate(&self) -> Result<(), String> {
        if self.sidebar_width < 180 || self.bottom_height < 120 {
            return Err("Panel sizes are below the supported minimum".into());
        }
        Ok(())
    }
}
