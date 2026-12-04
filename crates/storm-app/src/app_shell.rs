mod closing;
mod git;
#[cfg(test)]
mod tests;
mod updating;
mod view;

use crate::{
    commands,
    workspace::{ProjectEvent, ProjectWorkspace},
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        command::{Command, CommandItem, CommandState},
    },
    *,
};
use std::{collections::HashMap, path::PathBuf};
use storm_core::{CommandId, ProjectContext, ProjectId, Settings, ThemePreference};
use storm_platform::SettingsWriter;
use storm_project::{
    SessionStore, SessionWriter, WorkspaceSession, WorkspaceStore, WorkspaceWriter,
};

pub(crate) struct Startup {
    pub settings: Settings,
    pub settings_writer: SettingsWriter,
    pub sessions: SessionStore,
    pub checkpoints: SessionWriter,
    pub manifest: WorkspaceStore,
    pub manifest_writer: WorkspaceWriter,
    pub requested: Option<PathBuf>,
}
struct ProjectTab {
    id: ProjectId,
    root: PathBuf,
    workspace: Entity<ProjectWorkspace>,
    _events: Subscription,
}
pub(crate) struct AppShell {
    projects: Vec<ProjectTab>,
    active: Option<ProjectId>,
    next_id: u64,
    settings: Settings,
    settings_writer: SettingsWriter,
    sessions: SessionStore,
    checkpoints: SessionWriter,
    manifest: WorkspaceSession,
    manifest_writer: WorkspaceWriter,
    manifest_revision: u64,
    focus: FocusHandle,
    palette: Entity<CommandState>,
    tab_scroll: ScrollHandle,
    loading: bool,
    opening: bool,
    modal: bool,
    close: Option<closing::CloseJob>,
    close_revision: u64,
    updates: crate::updater::UpdateService,
    git_roots: Vec<PathBuf>,
    status: String,
    recent_available: HashMap<PathBuf, bool>,
}
impl AppShell {
    pub fn new(startup: Startup, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let manifest_store = startup.manifest;
        let session_store = startup.sessions.clone();
        let requested = startup.requested;
        let mut this = Self {
            projects: vec![],
            active: None,
            next_id: 1,
            settings: startup.settings,
            settings_writer: startup.settings_writer,
            sessions: startup.sessions,
            checkpoints: startup.checkpoints,
            manifest: WorkspaceSession::default(),
            manifest_writer: startup.manifest_writer,
            manifest_revision: 0,
            focus: cx.focus_handle().tab_stop(true),
            palette: cx.new(|cx| CommandState::new(window, cx)),
            tab_scroll: ScrollHandle::new(),
            loading: true,
            opening: false,
            modal: false,
            close: None,
            close_revision: 0,
            updates: crate::updater::UpdateService::new(),
            git_roots: vec![],
            status: String::new(),
            recent_available: HashMap::new(),
        };
        // Sparkle terminates NSApplication after our checkpoint instead of calling
        // request_quit. Stop child processes at actual termination, retaining the
        // complete IDE until then so an installation error can still unfreeze it.
        cx.on_app_quit(|this, cx| {
            this.shutdown_projects(cx);
            async {}
        })
        .detach();
        this.start_update_polling(cx);
        this.focus.focus(window, cx);
        this.restore(manifest_store, session_store, requested, window, cx);
        this
    }
    fn shutdown_projects(&mut self, cx: &mut Context<Self>) {
        for project in &self.projects {
            project
                .workspace
                .update(cx, |workspace, cx| workspace.shutdown(cx));
        }
    }
    fn restore(
        &mut self,
        store: WorkspaceStore,
        sessions: SessionStore,
        requested: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let work = cx.background_spawn(async move {
            let mut errors = vec![];
            let (mut manifest, writable) = match store.load_or_migrate(&sessions) {
                Ok(m) => (m, true),
                Err(e) => {
                    errors.push(format!("Workspace history preserved: {e:#}"));
                    (WorkspaceSession::default(), false)
                }
            };
            let mut projects = vec![];
            for path in manifest.open.clone() {
                match storm_project::open_project(&path) {
                    Ok(project) => {
                        if manifest.active.as_ref() == Some(&path) {
                            manifest.active = Some(project.root.clone());
                        }
                        for recent in &mut manifest.recent {
                            if *recent == path {
                                *recent = project.root.clone();
                            }
                        }
                        projects.push(project);
                    }
                    Err(e) => errors.push(format!("{}: {e:#}", path.display())),
                }
            }
            let requested = requested.map(|path| {
                storm_project::open_project(&path).map_err(|e| format!("{}: {e:#}", path.display()))
            });
            let mut seen = std::collections::BTreeSet::new();
            manifest.recent.retain(|p| seen.insert(p.clone()));
            (manifest, projects, requested, errors, writable)
        });
        cx.spawn_in(window, async move |owner, cx| {
            let (manifest, projects, requested, mut errors, writable) = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    let active = manifest.active.clone();
                    this.manifest = manifest;
                    for project in projects {
                        if let Err(e) = this.insert_project(project, false, window, cx) {
                            errors.push(e);
                        }
                    }
                    if let Some(id) = this
                        .projects
                        .iter()
                        .find(|p| Some(&p.root) == active.as_ref())
                        .map(|p| p.id)
                    {
                        this.activate(id, window, cx);
                    }
                    if let Some(requested) = requested {
                        match requested {
                            Ok(project) => {
                                if let Err(e) = this.insert_project(project, true, window, cx) {
                                    errors.push(e);
                                }
                            }
                            Err(e) => errors.push(e),
                        }
                    }
                    this.loading = false;
                    this.status = errors.join("\n");
                    if writable {
                        this.persist_manifest(cx);
                    }
                    this.check_recents(cx);
                    cx.notify();
                })
            });
        })
        .detach();
    }
    fn insert_project(
        &mut self,
        project: ProjectContext,
        recent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(tab) = self.projects.iter().find(|p| p.root == project.root) {
            let id = tab.id;
            if recent {
                self.manifest.opened(project.root.clone());
            }
            self.activate(id, window, cx);
            return Ok(());
        }
        if let Some(tab) = self
            .projects
            .iter()
            .find(|p| roots_overlap(&p.root, &project.root))
        {
            let message = format!(
                "{} overlaps the open project {}. Use its existing tab.",
                project.root.display(),
                tab.root.display()
            );
            let id = tab.id;
            self.activate(id, window, cx);
            return Err(message);
        }
        if self.projects.len() >= 100 {
            return Err("Close a project before opening another (limit 100).".into());
        }
        if self
            .git_roots
            .iter()
            .any(|root| project.root.starts_with(root))
        {
            return Err(
                "Wait for the Git operation in this worktree before opening another folder.".into(),
            );
        }
        let id = ProjectId(self.next_id);
        self.next_id += 1;
        let root = project.root.clone();
        let workspace = cx.new(|cx| {
            ProjectWorkspace::new(
                self.settings.clone(),
                Some(project),
                self.sessions.clone(),
                self.checkpoints.clone(),
                window,
                cx,
            )
        });
        let events = cx.subscribe_in(
            &workspace,
            window,
            move |this, _, event: &ProjectEvent, window, cx| match event {
                ProjectEvent::Dirty => cx.notify(),
                ProjectEvent::GitRequest(git, request) => {
                    this.run_git(id, git.clone(), *request.clone(), window, cx)
                }
            },
        );
        self.projects.push(ProjectTab {
            id,
            root: root.clone(),
            workspace,
            _events: events,
        });
        if recent {
            self.manifest.opened(root.clone());
        } else if !self.manifest.recent.contains(&root) {
            self.manifest.recent.push(root);
            self.manifest.recent.truncate(20);
        }
        self.activate(id, window, cx);
        Ok(())
    }
    pub fn active_id(&self) -> Option<ProjectId> {
        self.active
    }
    fn activate(&mut self, id: ProjectId, window: &mut Window, cx: &mut Context<Self>) {
        if self.active == Some(id) {
            return;
        }
        if self.modal
            || window.has_active_dialog(cx)
            || self.close.as_ref().is_some_and(|c| c.blocks_switch())
        {
            return;
        }
        if !self.projects.iter().any(|p| p.id == id) {
            return;
        }
        if let Some(old) = self.projects.iter().find(|p| Some(p.id) == self.active) {
            old.workspace
                .update(cx, |w, cx| w.set_visible(false, window, cx));
        }
        self.focus.focus(window, cx);
        self.active = Some(id);
        commands::update_menus(true, cx);
        let index = self.projects.iter().position(|p| p.id == id).unwrap();
        self.projects[index]
            .workspace
            .update(cx, |w, cx| w.set_visible(true, window, cx));
        self.tab_scroll.scroll_to_item(index);
        if !self.loading {
            self.persist_manifest(cx);
        }
        cx.notify();
    }
    pub fn dispatch(
        &mut self,
        command: CommandId,
        target: Option<ProjectId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            CommandId::OpenProject => self.open_project(window, cx),
            CommandId::CloseProject => {
                if let Some(id) = target {
                    self.request_close(vec![id], false, window, cx);
                }
            }
            CommandId::CheckUpdates => self.check_updates(cx),
            CommandId::Quit => self.request_quit(window, cx),
            CommandId::NextProject | CommandId::PreviousProject => {
                if self.projects.is_empty() {
                    return;
                }
                let index = self
                    .projects
                    .iter()
                    .position(|p| Some(p.id) == self.active)
                    .unwrap_or(0);
                let direction = if command == CommandId::NextProject {
                    1
                } else {
                    -1
                };
                let next =
                    (index as isize + direction).rem_euclid(self.projects.len() as isize) as usize;
                self.activate(self.projects[next].id, window, cx);
            }
            CommandId::ToggleTheme => {
                self.settings.theme = match self.settings.theme {
                    ThemePreference::Dark => ThemePreference::Light,
                    _ => ThemePreference::Dark,
                };
                ProjectWorkspace::apply_theme(&self.settings, cx);
                for tab in &self.projects {
                    tab.workspace
                        .update(cx, |w, cx| w.apply_settings(&self.settings, cx));
                }
                let receipt = self.settings_writer.save(self.settings.clone());
                cx.spawn(async move |owner, cx| {
                    if let Ok(Err(error)) = receipt.recv().await {
                        let _ = owner.update(cx, |this, cx| {
                            this.status = format!("Settings were not saved: {error}");
                            cx.notify();
                        });
                    }
                })
                .detach();
                cx.notify();
            }
            CommandId::CommandPalette => self.open_palette(window, cx),
            _ => {
                if self.modal {
                    return;
                }
                if let Some(tab) = self.projects.iter().find(|p| Some(p.id) == target) {
                    tab.workspace
                        .update(cx, |w, cx| w.dispatch(command, window, cx));
                }
            }
        }
    }
    fn open_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading
            || self.opening
            || self.close.is_some()
            || self.modal
            || window.has_active_dialog(cx)
        {
            return;
        }
        self.opening = true;
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open project".into()),
        });
        cx.spawn_in(window, async move |owner, cx| {
            let result = selection.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    this.opening = false;
                    match result {
                        Ok(Ok(Some(paths))) => {
                            if let Some(path) = paths.into_iter().next() {
                                this.open_path(path, window, cx);
                            }
                        }
                        Ok(Ok(None)) => {}
                        other => {
                            this.status = format!("Cannot choose project: {other:?}");
                            cx.notify();
                        }
                    }
                })
            });
        })
        .detach();
        cx.notify();
    }
    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.opening || self.close.is_some() {
            return;
        }
        self.opening = true;
        let work = cx.background_spawn(async move {
            storm_project::open_project(&path).map_err(|e| format!("{}: {e:#}", path.display()))
        });
        cx.spawn_in(window, async move |owner, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    this.opening = false;
                    this.status = match result {
                        Ok(project) => this
                            .insert_project(project, true, window, cx)
                            .err()
                            .unwrap_or_default(),
                        Err(e) => format!("Cannot open project: {e}"),
                    };
                    this.persist_manifest(cx);
                    this.check_recents(cx);
                    cx.notify();
                })
            });
        })
        .detach();
        cx.notify();
    }
    fn snapshot(&self) -> WorkspaceSession {
        let mut snapshot = self.manifest.clone();
        snapshot.open = self.projects.iter().map(|p| p.root.clone()).collect();
        snapshot.active = self
            .projects
            .iter()
            .find(|p| Some(p.id) == self.active)
            .map(|p| p.root.clone());
        snapshot
    }
    fn persist_manifest(&mut self, cx: &mut Context<Self>) {
        self.manifest = self.snapshot();
        self.manifest_revision += 1;
        let revision = self.manifest_revision;
        let receipt = self.manifest_writer.save(self.manifest.clone());
        cx.spawn(async move |owner, cx| {
            let result = receipt.recv().await;
            let _ = owner.update(cx, |this, cx| {
                if revision == this.manifest_revision && !matches!(result, Ok(Ok(()))) {
                    this.status = format!("Workspace was not saved: {result:?}");
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn check_recents(&mut self, cx: &mut Context<Self>) {
        let paths = self.manifest.recent.clone();
        let work = cx.background_spawn(async move {
            paths
                .into_iter()
                .map(|p| {
                    let available = p.is_dir();
                    (p, available)
                })
                .collect()
        });
        cx.spawn(async move |owner, cx| {
            let available = work.await;
            let _ = owner.update(cx, |this, cx| {
                this.recent_available = available;
                cx.notify();
            });
        })
        .detach();
    }
    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal || window.has_active_dialog(cx) {
            return;
        }
        self.palette.update(cx, |s, cx| s.set_query("", window, cx));
        let state = self.palette.clone();
        let has_project = self.active.is_some();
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
                                    .filter(|c| {
                                        *c != CommandId::CommandPalette
                                            && (has_project
                                                || matches!(
                                                    c,
                                                    CommandId::OpenProject
                                                        | CommandId::ToggleTheme
                                                        | CommandId::CheckUpdates
                                                        | CommandId::Quit
                                                ))
                                    })
                                    .map(|c| {
                                        CommandItem::new()
                                            .label(c.label())
                                            .action(commands::action(c))
                                    }),
                            )
                            .on_confirm(|_, w, cx| w.close_dialog(cx)),
                    )
                })
        });
        self.palette.update(cx, |s, cx| s.focus(window, cx));
    }
}
fn roots_overlap(a: &std::path::Path, b: &std::path::Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}
