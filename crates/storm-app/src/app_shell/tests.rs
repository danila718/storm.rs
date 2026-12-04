use super::{AppShell, Startup};
use gpui_kit::test::{TestQueryExt, TestWindowExt};
use gpui_kit::{
    self as gpui, AnyWindowHandle, App, AppContext, Entity, TestAppContext, WindowOptions, px, size,
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use storm_core::{CommandId, Settings};
use storm_platform::{SettingsStore, SettingsWriter};
use storm_project::{SessionStore, SessionWriter, WorkspaceStore, WorkspaceWriter};

struct Fixture {
    _dir: tempfile::TempDir,
    data: PathBuf,
    a: PathBuf,
    b: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let a = root.join("a/api");
        let b = root.join("b/api");
        let data = root.join("data");
        for p in [&a, &b, &data] {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(a.join("file.txt"), "alpha\n").unwrap();
        fs::write(b.join("file.txt"), "beta\n").unwrap();
        Self {
            _dir: dir,
            data,
            a,
            b,
        }
    }
    fn startup(&self) -> Startup {
        let sessions = SessionStore::new(self.data.join("sessions"));
        let manifest = WorkspaceStore::new(self.data.join("workspace.json"));
        Startup {
            settings: Settings::default(),
            settings_writer: SettingsWriter::new(SettingsStore::new(
                self.data.join("settings.json"),
            ))
            .unwrap(),
            checkpoints: SessionWriter::new(sessions.clone()).unwrap(),
            sessions,
            manifest_writer: WorkspaceWriter::new(manifest.clone()).unwrap(),
            manifest,
            requested: None,
        }
    }
}
fn shell(cx: &mut TestAppContext, fixture: &Fixture) -> (AnyWindowHandle, Entity<AppShell>) {
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui::init(cx);
        crate::workspace::ProjectWorkspace::apply_theme(&Settings::default(), cx);
    });
    let startup = fixture.startup();
    let (window, shell) = cx.update(|cx| {
        gpui::open_window(
            WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds {
                    origin: gpui::Point::default(),
                    size: size(px(1280.), px(900.)),
                })),
                ..gpui::component::TitleBar::window_options()
            },
            cx,
            |window, cx| cx.new(|cx| AppShell::new(startup, window, cx)),
        )
        .unwrap()
    });
    pump(cx, |cx| !shell.read(cx).loading);
    (window, shell)
}
// Checkpoint writers are real OS threads. Let them run between deterministic UI ticks.
fn pump(cx: &mut TestAppContext, mut ready: impl FnMut(&App) -> bool) {
    for _ in 0..3000 {
        cx.run_until_parked();
        if cx.read(&mut ready) {
            return;
        }
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("UI workflow did not settle");
}
fn wait_prompt(cx: &mut TestAppContext) {
    for _ in 0..3000 {
        cx.run_until_parked();
        if cx.has_pending_prompt() {
            return;
        }
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("Close prompt did not appear");
}
fn open(cx: &mut TestAppContext, window: AnyWindowHandle, shell: &Entity<AppShell>, path: &Path) {
    window
        .update(cx, |_, w, cx| {
            shell.update(cx, |s, cx| s.open_path(path.into(), w, cx))
        })
        .unwrap();
    pump(cx, |cx| {
        let s = shell.read(cx);
        !s.opening
            && s.projects
                .iter()
                .all(|p| p.workspace.read(cx).busy_reason().is_none())
    });
}
fn close(cx: &mut TestAppContext, window: AnyWindowHandle, shell: &Entity<AppShell>, index: usize) {
    window
        .update(cx, |_, w, cx| {
            shell.update(cx, |s, cx| {
                s.request_close(vec![s.projects[index].id], false, w, cx)
            })
        })
        .unwrap();
}

fn open_document(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    project: &Entity<crate::workspace::ProjectWorkspace>,
    path: &Path,
) -> Entity<storm_editor::Document> {
    window
        .update(cx, |_, w, cx| {
            project.update(cx, |p, cx| p.dispatch(CommandId::OpenFileDialog, w, cx))
        })
        .unwrap();
    cx.simulate_path_prompt_response(|_| Some(vec![path.to_path_buf()]));
    pump(cx, |cx| project.read(cx).test_document(cx).is_some());
    cx.read(|cx| project.read(cx).test_document(cx).unwrap())
}
fn edit(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    document: &Entity<storm_editor::Document>,
    text: &str,
) {
    window
        .update(cx, |_, w, cx| {
            document.update(cx, |d, cx| {
                d.buffer.update(cx, |s, cx| s.insert(text, w, cx))
            })
        })
        .unwrap();
    cx.run_until_parked();
}
fn git(root: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[gpui::test]
fn projects_keep_entities_and_drafts_close_inactive_and_restore_empty(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let (window, shell) = shell(cx, &fixture);
    open(cx, window, &shell, &fixture.a);
    let (a_id, a) = cx.read(|cx| {
        let s = shell.read(cx);
        (s.projects[0].id, s.projects[0].workspace.clone())
    });
    window
        .update(cx, |_, w, cx| {
            a.update(cx, |p, cx| p.dispatch(CommandId::OpenFileDialog, w, cx))
        })
        .unwrap();
    cx.simulate_path_prompt_response(|_| Some(vec![fixture.a.join("file.txt")]));
    pump(cx, |cx| {
        !a.read(cx).dirty_names(cx).is_empty() || a.read(cx).test_document(cx).is_some()
    });
    let document = cx.read(|cx| a.read(cx).test_document(cx).unwrap());
    window
        .update(cx, |_, w, cx| {
            document.update(cx, |doc, cx| {
                doc.focus(w, cx);
                doc.buffer
                    .update(cx, |state, cx| state.insert("draft 😀 ", w, cx));
            })
        })
        .unwrap();
    pump(cx, |cx| a.read(cx).dirty(cx));
    let draft = cx.read(|cx| document.read(cx).snapshot(cx).text.to_string());
    open(cx, window, &shell, &fixture.b);
    let b_id = cx.read(|cx| shell.read(cx).active.unwrap());
    // Duplicate canonical root (including a symlink) activates the same live entity.
    let alias = fixture.a.parent().unwrap().join("alias");
    std::os::unix::fs::symlink(&fixture.a, &alias).unwrap();
    open(cx, window, &shell, &alias);
    cx.read(|cx| {
        let s = shell.read(cx);
        assert_eq!(s.projects.len(), 2);
        assert_eq!(s.active, Some(a_id));
        assert_eq!(s.projects[0].workspace, a);
        assert_eq!(&*document.read(cx).snapshot(cx).text, draft);
    });
    // Editor history belongs to the retained document, including its cursor.
    let cursor = cx.read(|cx| document.read(cx).cursor(cx));
    window
        .update(cx, |_, w, cx| {
            w.render_frame(cx);
            document.update(cx, |d, cx| d.focus(w, cx));
            w.press("cmd-z", cx);
        })
        .unwrap();
    pump(cx, |cx| &*document.read(cx).snapshot(cx).text == "alpha\n");
    window
        .update(cx, |_, w, cx| {
            w.render_frame(cx);
            w.press("cmd-shift-z", cx);
        })
        .unwrap();
    pump(cx, |cx| *document.read(cx).snapshot(cx).text == draft);
    assert_eq!(cx.read(|cx| document.read(cx).cursor(cx)), cursor);
    window
        .update(cx, |_, w, cx| {
            shell.update(cx, |s, cx| s.activate(b_id, w, cx))
        })
        .unwrap();
    close(cx, window, &shell, 0);
    wait_prompt(cx);
    assert!(cx.pending_prompt().unwrap().1.contains("file.txt"));
    cx.simulate_prompt_answer("Keep drafts & close");
    pump(cx, |cx| shell.read(cx).close.is_none());
    cx.read(|cx| {
        let s = shell.read(cx);
        assert_eq!(s.active, Some(b_id));
        assert_eq!(s.projects.len(), 1);
    });
    assert_eq!(
        fs::read_to_string(fixture.a.join("file.txt")).unwrap(),
        "alpha\n"
    );
    let stored = SessionStore::new(fixture.data.join("sessions"))
        .load(&fixture.a)
        .unwrap()
        .unwrap();
    assert_eq!(stored.documents[0].draft.as_deref(), Some(draft.as_str()));
    open(cx, window, &shell, &fixture.a);
    cx.read(|cx| {
        let s = shell.read(cx);
        let reopened = &s.projects[1];
        assert_ne!(reopened.id, a_id);
        assert_eq!(
            &*reopened
                .workspace
                .read(cx)
                .test_document(cx)
                .unwrap()
                .read(cx)
                .snapshot(cx)
                .text,
            draft
        );
    });
    close(cx, window, &shell, 1);
    wait_prompt(cx);
    cx.simulate_prompt_answer("Save all & close");
    pump(cx, |cx| shell.read(cx).close.is_none());
    assert_eq!(
        fs::read_to_string(fixture.a.join("file.txt")).unwrap(),
        draft
    );
    close(cx, window, &shell, 0);
    pump(cx, |cx| {
        shell.read(cx).projects.is_empty() && shell.read(cx).close.is_none()
    });
    assert!(
        WorkspaceStore::new(fixture.data.join("workspace.json"))
            .load()
            .unwrap()
            .unwrap()
            .open
            .is_empty()
    );
    window
        .update(cx, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find_by_label("Recent projects").is_some());
        })
        .unwrap();
}

#[gpui::test]
fn manifest_error_keeps_project_open(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let (window, shell) = shell(cx, &fixture);
    open(cx, window, &shell, &fixture.a);
    let receipt = cx.read(|cx| {
        let s = shell.read(cx);
        s.manifest_writer.save(s.snapshot())
    });
    receipt.recv_blocking().unwrap().unwrap();
    let path = fixture.data.join("workspace.json");
    let original = fs::read(&path).unwrap();
    fs::write(&path, b"{broken").unwrap();
    close(cx, window, &shell, 0);
    pump(cx, |cx| shell.read(cx).close.is_none());
    cx.read(|cx| {
        let s = shell.read(cx);
        assert_eq!(s.projects.len(), 1);
        assert!(s.status.contains("Close cancelled"));
    });
    assert_eq!(fs::read(&path).unwrap(), b"{broken");
    fs::write(&path, original).unwrap();
    close(cx, window, &shell, 0);
    pump(cx, |cx| shell.read(cx).projects.is_empty());
}

#[gpui::test]
fn shared_worktree_checkout_protects_other_project_and_reloads_its_buffer(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let root = f.data.parent().unwrap();
    git(root, &["init", "-b", "master"]);
    git(root, &["config", "user.name", "Storm test"]);
    git(root, &["config", "user.email", "storm@example.invalid"]);
    git(root, &["add", "a", "b"]);
    git(root, &["commit", "-m", "initial"]);
    git(root, &["checkout", "-b", "feature"]);
    fs::write(f.b.join("file.txt"), "feature version\n").unwrap();
    git(root, &["commit", "-am", "feature"]);
    git(root, &["checkout", "master"]);
    let (window, shell) = shell(cx, &f);
    open(cx, window, &shell, &f.a);
    open(cx, window, &shell, &f.b);
    let (a_id, b_id, b) = cx.read(|cx| {
        let s = shell.read(cx);
        (
            s.projects[0].id,
            s.projects[1].id,
            s.projects[1].workspace.clone(),
        )
    });
    let doc = open_document(cx, window, &b, &f.b.join("file.txt"));
    edit(cx, window, &doc, "draft ");
    let view = window
        .update(cx, |_, w, cx| {
            cx.new(|cx| crate::git_view::GitView::new(f.a.clone(), w, cx))
        })
        .unwrap();
    let repository = storm_git::Repository::discover(&f.a).unwrap();
    let request = || crate::git_view::Request {
        repository: repository.clone(),
        stamp: repository.status().unwrap().stamp,
        operation: storm_git::Operation::SwitchBranch("feature".into()),
    };
    window
        .update(cx, |_, w, cx| {
            shell.update(cx, |s, cx| s.run_git(a_id, view.clone(), request(), w, cx))
        })
        .unwrap();
    wait_prompt(cx);
    assert!(
        cx.pending_prompt()
            .unwrap()
            .1
            .contains(&f.b.display().to_string())
    );
    cx.simulate_prompt_answer("Cancel");
    pump(cx, |cx| !shell.read(cx).modal);
    assert_eq!(repository.status().unwrap().branch, "master");
    assert_eq!(fs::read_to_string(f.b.join("file.txt")).unwrap(), "beta\n");
    assert!(cx.read(|cx| doc.read(cx).dirty(cx)));
    window
        .update(cx, |_, w, cx| {
            shell.update(cx, |s, cx| s.run_git(a_id, view.clone(), request(), w, cx))
        })
        .unwrap();
    wait_prompt(cx);
    cx.simulate_prompt_answer("Save files");
    pump(cx, |cx| {
        !shell.read(cx).modal && b.read(cx).busy_reason().is_none() && !doc.read(cx).dirty(cx)
    });
    assert_eq!(
        fs::read_to_string(f.b.join("file.txt")).unwrap(),
        "draft beta\n"
    );
    git(root, &["commit", "-am", "saved draft"]);
    window
        .update(cx, |_, w, cx| {
            shell.update(cx, |s, cx| {
                s.run_git(a_id, view.clone(), request(), w, cx);
                assert!(!doc.read(cx).buffer.read(cx).is_editable());
                s.request_close(vec![b_id], false, w, cx);
                s.cancel_close(cx);
                // Cancelling a waiting close must not release Git's edit lock.
                assert!(!doc.read(cx).buffer.read(cx).is_editable());
            })
        })
        .unwrap();
    pump(cx, |cx| shell.read(cx).git_roots.is_empty());
    cx.read(|cx| {
        assert_eq!(shell.read(cx).active, Some(b_id));
        assert_eq!(&*doc.read(cx).snapshot(cx).text, "feature version\n");
        assert!(doc.read(cx).buffer.read(cx).is_editable());
    });
}

#[gpui::test]
fn save_conflict_and_recovery_failure_keep_drafts_open(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (window, shell) = shell(cx, &f);
    open(cx, window, &shell, &f.a);
    let a = cx.read(|cx| shell.read(cx).projects[0].workspace.clone());
    let doc = open_document(cx, window, &a, &f.a.join("file.txt"));
    edit(cx, window, &doc, "draft ");
    fs::write(f.a.join("file.txt"), "external\n").unwrap();
    close(cx, window, &shell, 0);
    wait_prompt(cx);
    cx.simulate_prompt_answer("Save all & close");
    pump(cx, |cx| shell.read(cx).close.is_none());
    cx.read(|cx| {
        assert_eq!(shell.read(cx).projects.len(), 1);
        assert!(doc.read(cx).dirty(cx));
        assert!(doc.read(cx).buffer.read(cx).is_editable());
    });
    assert_eq!(
        fs::read_to_string(f.a.join("file.txt")).unwrap(),
        "external\n"
    );
    // Replace the recovery directory with a regular file: checkpoint cannot succeed.
    let receipt = cx.update(|cx| a.update(cx, |p, cx| p.close_checkpoint(cx).unwrap().unwrap()));
    receipt.recv_blocking().unwrap().unwrap();
    let sessions = f.data.join("sessions");
    fs::rename(&sessions, f.data.join("sessions-backup")).unwrap();
    fs::write(&sessions, "unwritable recovery directory").unwrap();
    cx.update(|cx| a.update(cx, |p, cx| p.freeze(false, cx)));
    close(cx, window, &shell, 0);
    wait_prompt(cx);
    cx.simulate_prompt_answer("Keep drafts & close");
    pump(cx, |cx| shell.read(cx).close.is_none());
    cx.read(|cx| {
        assert_eq!(shell.read(cx).projects.len(), 1);
        assert_eq!(&*doc.read(cx).snapshot(cx).text, "draft alpha\n");
        assert!(doc.read(cx).buffer.read(cx).is_editable());
    });
}

#[gpui::test]
fn restore_order_active_panels_missing_recent_and_explicit_empty(cx: &mut TestAppContext) {
    use storm_project::{SavedDocument, Session, WorkspaceSession};
    let f = Fixture::new();
    let store = SessionStore::new(f.data.join("sessions"));
    for (root, width, text) in [(&f.a, 310, "alpha\n"), (&f.b, 470, "beta\n")] {
        let mut panels = Settings::default().panels();
        panels.sidebar_width = width;
        store
            .save(&Session {
                schema: 2,
                root: root.clone(),
                documents: vec![SavedDocument {
                    path: "file.txt".into(),
                    group: 0,
                    cursor: (0, 3),
                    draft: Some(format!("draft {text}")),
                    baseline: Some(text.into()),
                }],
                active: [Some("file.txt".into()), None],
                active_group: 0,
                split: false,
                split_sizes: None,
                panels: Some(panels),
            })
            .unwrap();
    }
    let missing = f.data.join("missing");
    WorkspaceStore::new(f.data.join("workspace.json"))
        .save(&WorkspaceSession {
            schema: 1,
            open: vec![f.a.clone(), f.b.clone()],
            active: Some(f.a.clone()),
            recent: vec![missing.clone(), f.b.clone(), f.a.clone()],
        })
        .unwrap();
    let (window, shell) = shell(cx, &f);
    pump(cx, |cx| {
        shell
            .read(cx)
            .projects
            .iter()
            .all(|p| p.workspace.read(cx).busy_reason().is_none())
            && shell.read(cx).recent_available.get(&missing) == Some(&false)
    });
    cx.read(|cx| {
        let s = shell.read(cx);
        assert_eq!(s.snapshot().open, vec![f.a.clone(), f.b.clone()]);
        assert_eq!(s.snapshot().active, Some(f.a.clone()));
        assert_eq!(s.manifest.recent[0], missing);
    });
    // Overlapping roots activate the existing project and do not add a third tab.
    open(cx, window, &shell, f.a.parent().unwrap());
    cx.read(|cx| {
        assert_eq!(shell.read(cx).projects.len(), 2);
        assert!(shell.read(cx).status.contains("overlaps"));
    });
    // A project command captured for B stays in B even while A is active.
    let b_id = cx.read(|cx| shell.read(cx).projects[1].id);
    window
        .update(cx, |_, w, cx| {
            shell.update(cx, |s, cx| {
                s.dispatch(CommandId::ToggleSidebar, Some(b_id), w, cx);
                s.dispatch(CommandId::ToggleTheme, None, w, cx);
            })
        })
        .unwrap();
    close(cx, window, &shell, 0);
    wait_prompt(cx);
    cx.simulate_prompt_answer("Keep drafts & close");
    pump(cx, |cx| shell.read(cx).close.is_none());
    assert_eq!(cx.read(|cx| shell.read(cx).active), Some(b_id));
    close(cx, window, &shell, 0);
    wait_prompt(cx);
    cx.simulate_prompt_answer("Keep drafts & close");
    pump(cx, |cx| shell.read(cx).projects.is_empty());
    let a = store.load(&f.a).unwrap().unwrap();
    let b = store.load(&f.b).unwrap().unwrap();
    assert_eq!(a.panels.as_ref().unwrap().sidebar_width, 310);
    assert_eq!(b.panels.as_ref().unwrap().sidebar_width, 470);
    assert!(a.panels.unwrap().sidebar_visible);
    assert!(!b.panels.unwrap().sidebar_visible);
    assert_eq!(a.documents[0].cursor, (0, 3));
    // An intentional empty manifest wins over legacy last-project on restart.
    fs::write(
        f.data.join("sessions/last-project.json"),
        serde_json::to_vec(&f.a).unwrap(),
    )
    .unwrap();
    let manifest = WorkspaceStore::new(f.data.join("workspace.json"))
        .load_or_migrate(&store)
        .unwrap();
    assert!(manifest.open.is_empty());
    // Remove recent via the rendered button; neither files nor drafts are removed.
    window
        .update(cx, |_, w, cx| {
            w.render_frame(cx);
            w.click(("recent-remove", 0usize), cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!cx.read(|cx| shell.read(cx).manifest.recent.contains(&missing)));
    assert!(store.load(&f.a).unwrap().is_some());
    assert!(f.a.join("file.txt").is_file());
}

#[gpui::test]
fn hidden_terminal_runs_and_closing_project_stops_only_its_sessions(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (window, shell) = shell(cx, &f);
    open(cx, window, &shell, &f.a);
    let (a_id, a) = cx.read(|cx| {
        let s = shell.read(cx);
        (s.projects[0].id, s.projects[0].workspace.clone())
    });
    window
        .update(cx, |_, w, cx| {
            a.update(cx, |p, cx| p.dispatch(CommandId::StartTools, w, cx))
        })
        .unwrap();
    pump(cx, |cx| {
        a.read(cx)
            .test_terminal()
            .is_some_and(|t| t.read(cx).test_view().is_some())
    });
    let a_term = cx.read(|cx| a.read(cx).test_terminal().unwrap());
    let a_view = cx.read(|cx| a_term.read(cx).test_view().unwrap());
    let a_weak = a_view.downgrade();
    cx.update(|cx| {
        a_view.update(cx, |v, cx| {
            v.test_send("sleep 0.1; printf 'hidden-%s\n' ready\n", cx)
        })
    });
    open(cx, window, &shell, &f.b);
    let b = cx.read(|cx| shell.read(cx).projects[1].workspace.clone());
    window
        .update(cx, |_, w, cx| {
            b.update(cx, |p, cx| p.dispatch(CommandId::StartTools, w, cx))
        })
        .unwrap();
    pump(cx, |cx| {
        b.read(cx)
            .test_terminal()
            .is_some_and(|t| t.read(cx).test_view().is_some())
            && a_view.read(cx).test_text().contains("hidden-ready")
    });
    let b_term = cx.read(|cx| b.read(cx).test_terminal().unwrap());
    let b_view = cx.read(|cx| b_term.read(cx).test_view().unwrap());
    // A Git preview that arrives after switching may update A, but cannot steal B's focus.
    let before = window
        .update(cx, |_, w, cx| {
            w.render_frame(cx);
            w.focused(cx)
        })
        .unwrap();
    let a_git = cx.read(|cx| a.read(cx).test_git().unwrap());
    cx.update(|cx| a_git.update(cx, |_, cx| cx.emit(crate::git_view::GitEvent::Preview)));
    cx.run_until_parked();
    assert_eq!(window.update(cx, |_, w, cx| w.focused(cx)).unwrap(), before);
    drop(a_view);
    // Clicking an inactive tab's X must not also select its parent tab.
    window
        .update(cx, |_, w, cx| {
            w.render_frame(cx);
            w.click(("close-project", a_id.0), cx);
        })
        .unwrap();
    wait_prompt(cx);
    assert!(cx.pending_prompt().unwrap().1.contains("Shell 1"));
    cx.simulate_prompt_answer("Cancel");
    pump(cx, |cx| shell.read(cx).close.is_none());
    assert!(a_weak.upgrade().is_some());
    close(cx, window, &shell, 0);
    wait_prompt(cx);
    cx.simulate_prompt_answer("Close project & stop terminals");
    pump(cx, |cx| shell.read(cx).projects.len() == 1);
    window.update(cx, |_, w, cx| w.render_frame(cx)).unwrap();
    cx.run_until_parked();
    assert!(a_weak.upgrade().is_none());
    cx.read(|cx| {
        assert_eq!(shell.read(cx).projects[0].workspace, b);
        assert!(a_term.read(cx).running_names(cx).is_empty());
        assert!(!b_view.read(cx).exited());
    });
    cx.update(|cx| b_view.update(cx, |v, cx| v.test_send("printf 'still-%s\n' alive\n", cx)));
    pump(cx, |cx| b_view.read(cx).test_text().contains("still-alive"));
    drop(b_view);
    close(cx, window, &shell, 0);
    wait_prompt(cx);
    cx.simulate_prompt_answer("Close project & stop terminals");
    pump(cx, |cx| shell.read(cx).projects.is_empty());
}

#[gpui::test]
fn quit_checkpoints_inactive_drafts_and_preserves_open_manifest(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (window, shell) = shell(cx, &f);
    open(cx, window, &shell, &f.a);
    let a = cx.read(|cx| shell.read(cx).projects[0].workspace.clone());
    let doc = open_document(cx, window, &a, &f.a.join("file.txt"));
    edit(cx, window, &doc, "quit draft ");
    open(cx, window, &shell, &f.b);
    window
        .update(cx, |_, w, cx| {
            shell.update(cx, |s, cx| s.request_quit(w, cx))
        })
        .unwrap();
    wait_prompt(cx);
    assert_eq!(cx.pending_prompt().unwrap().0, "Quit Storm?");
    cx.simulate_prompt_answer("Keep drafts & close");
    pump(cx, |cx| shell.read(cx).close.is_none());
    let manifest = WorkspaceStore::new(f.data.join("workspace.json"))
        .load()
        .unwrap()
        .unwrap();
    assert_eq!(manifest.open, vec![f.a.clone(), f.b.clone()]);
    assert_eq!(manifest.active, Some(f.b.clone()));
    let recovery = SessionStore::new(f.data.join("sessions"))
        .load(&f.a)
        .unwrap()
        .unwrap();
    assert_eq!(
        recovery.documents[0].draft.as_deref(),
        Some("quit draft alpha\n")
    );
}

struct TestUpdater {
    state: std::rc::Rc<std::cell::RefCell<crate::updater::Snapshot>>,
    installs: std::rc::Rc<std::cell::Cell<usize>>,
    on_install: Box<dyn Fn()>,
}

#[gpui::test]
fn updates_are_available_on_welcome_and_preferences_persist(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (window, shell) = shell(cx, &f);
    window
        .update(cx, |_, w, cx| {
            crate::commands::register(&shell, cx);
            w.activate_window();
            w.render_frame(cx);
            // Same action as the native Storm menu, also available with no project.
            w.dispatch_action(Box::new(crate::commands::CheckUpdates), cx);
        })
        .unwrap();
    pump(cx, |cx| shell.read(cx).updates.visible);
    window
        .update(cx, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find_by_label("Hide updates").is_some());
            w.click("updates-automatic", cx);
        })
        .unwrap();
    pump(cx, |cx| !shell.read(cx).settings.automatic_update_checks);
    let receipt =
        cx.update(|cx| shell.update(cx, |s, _| s.settings_writer.save(s.settings.clone())));
    receipt.recv_blocking().unwrap().unwrap();
    assert!(
        !SettingsStore::new(f.data.join("settings.json"))
            .load()
            .unwrap()
            .automatic_update_checks
    );
    window
        .update(cx, |_, w, cx| {
            w.render_frame(cx);
            w.click("updates-hide", cx);
        })
        .unwrap();
    pump(cx, |cx| !shell.read(cx).updates.visible);
}

#[gpui::test]
fn native_app_termination_explicitly_stops_hidden_project_tools(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (window, shell) = shell(cx, &f);
    open(cx, window, &shell, &f.a);
    let a = cx.read(|cx| shell.read(cx).projects[0].workspace.clone());
    window
        .update(cx, |_, w, cx| {
            a.update(cx, |p, cx| p.dispatch(CommandId::StartTools, w, cx));
        })
        .unwrap();
    pump(cx, |cx| {
        a.read(cx)
            .test_terminal()
            .is_some_and(|t| t.read(cx).test_view().is_some())
    });
    let panel = cx.read(|cx| a.read(cx).test_terminal().unwrap());
    let view = cx.read(|cx| panel.read(cx).test_view().unwrap().downgrade());
    open(cx, window, &shell, &f.b);
    // This is the GPUI callback used by applicationWillTerminate, not request_quit.
    cx.update(|cx| cx.shutdown());
    cx.read(|cx| {
        assert!(a.read(cx).test_terminal().is_none());
        assert!(panel.read(cx).running_names(cx).is_empty());
    });
    assert!(view.upgrade().is_none());
}
impl crate::updater::Backend for TestUpdater {
    fn snapshot(&self) -> crate::updater::Snapshot {
        self.state.borrow().clone()
    }
    fn check(&mut self, _: bool) -> bool {
        false
    }
    fn download(&mut self) -> bool {
        false
    }
    fn cancel(&mut self) -> bool {
        false
    }
    fn install_after_checkpoint(&mut self) -> bool {
        (self.on_install)();
        self.installs.set(self.installs.get() + 1);
        self.state.borrow_mut().phase = crate::updater::Phase::Installing;
        true
    }
}

#[gpui::test]
fn update_cancel_checkpoint_three_projects_and_late_error_preserve_drafts(cx: &mut TestAppContext) {
    use crate::updater::{Phase, Snapshot, UpdateService};
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };
    let f = Fixture::new();
    let c = f.a.parent().unwrap().join("third");
    fs::create_dir(&c).unwrap();
    let (window, shell) = shell(cx, &f);
    open(cx, window, &shell, &f.a);
    let a = cx.read(|cx| shell.read(cx).projects[0].workspace.clone());
    let doc = open_document(cx, window, &a, &f.a.join("file.txt"));
    edit(cx, window, &doc, "update draft ");
    open(cx, window, &shell, &f.b);
    open(cx, window, &shell, &c);
    let installs = Rc::new(Cell::new(0));
    let state = Rc::new(RefCell::new(Snapshot {
        phase: Phase::Ready,
        ..Snapshot::default()
    }));
    let data = f.data.clone();
    let roots = vec![f.a.clone(), f.b.clone(), c.clone()];
    let backend = TestUpdater {
        state: state.clone(),
        installs: installs.clone(),
        on_install: Box::new(move || {
            // These assertions run at the exact boundary where installation is authorized.
            let manifest = WorkspaceStore::new(data.join("workspace.json"))
                .load()
                .unwrap()
                .unwrap();
            assert_eq!(manifest.open, roots);
            assert_eq!(manifest.active, roots.last().cloned());
            let recovery = SessionStore::new(data.join("sessions"))
                .load(&roots[0])
                .unwrap()
                .unwrap();
            assert_eq!(
                recovery.documents[0].draft.as_deref(),
                Some("update draft alpha\n")
            );
            assert!(
                SettingsStore::new(data.join("settings.json"))
                    .load()
                    .is_ok()
            );
        }),
    };
    cx.update(|cx| {
        shell.update(cx, |s, _| {
            s.updates = UpdateService::with_backend(Box::new(backend))
        })
    });
    window
        .update(cx, |_, w, cx| {
            shell.update(cx, |s, cx| s.request_update_restart(w, cx))
        })
        .unwrap();
    wait_prompt(cx);
    cx.simulate_prompt_answer("Cancel");
    pump(cx, |cx| shell.read(cx).close.is_none());
    assert_eq!(installs.get(), 0);
    window
        .update(cx, |_, w, cx| {
            shell.update(cx, |s, cx| {
                s.request_update_restart(w, cx);
                s.request_update_restart(w, cx);
            })
        })
        .unwrap();
    wait_prompt(cx);
    cx.simulate_prompt_answer("Keep drafts & close");
    pump(cx, |_| installs.get() == 1);
    cx.read(|cx| {
        assert_eq!(shell.read(cx).projects.len(), 3);
        assert!(doc.read(cx).dirty(cx));
    });
    // Installation failure must not tear down buffers; editing becomes possible again.
    state.borrow_mut().phase = Phase::Error;
    pump(cx, |cx| shell.read(cx).close.is_none());
    edit(cx, window, &doc, "after error ");
    cx.read(|cx| assert!(doc.read(cx).snapshot(cx).text.contains("after error")));
    assert_eq!(installs.get(), 1);
}

#[gpui::test]
fn update_recovery_failure_never_authorizes_install(cx: &mut TestAppContext) {
    use crate::updater::{Phase, Snapshot, UpdateService};
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };
    let f = Fixture::new();
    let (window, shell) = shell(cx, &f);
    open(cx, window, &shell, &f.a);
    let a = cx.read(|cx| shell.read(cx).projects[0].workspace.clone());
    let doc = open_document(cx, window, &a, &f.a.join("file.txt"));
    edit(cx, window, &doc, "keep me ");
    let installs = Rc::new(Cell::new(0));
    cx.update(|cx| {
        shell.update(cx, |s, _| {
            s.updates = UpdateService::with_backend(Box::new(TestUpdater {
                state: Rc::new(RefCell::new(Snapshot {
                    phase: Phase::Ready,
                    ..Snapshot::default()
                })),
                installs: installs.clone(),
                on_install: Box::new(|| panic!("Install must not run")),
            }))
        })
    });
    // Break the manifest only after pending saves have acknowledged successfully.
    let receipt = cx.update(|cx| shell.update(cx, |s, _| s.manifest_writer.save(s.snapshot())));
    receipt.recv_blocking().unwrap().unwrap();
    fs::write(f.data.join("workspace.json"), "{broken").unwrap();
    window
        .update(cx, |_, w, cx| {
            shell.update(cx, |s, cx| s.request_update_restart(w, cx))
        })
        .unwrap();
    wait_prompt(cx);
    cx.simulate_prompt_answer("Keep drafts & close");
    pump(cx, |cx| shell.read(cx).close.is_none());
    assert_eq!(installs.get(), 0);
    edit(cx, window, &doc, "still editable ");
    cx.read(|cx| assert!(doc.read(cx).snapshot(cx).text.contains("still editable")));
}
