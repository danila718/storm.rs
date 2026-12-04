use super::super::ProjectWorkspace;
use gpui_kit::{
    self as gpui, AppContext, Bounds, Entity, Point, TestAppContext, WindowOptions, px, size,
    test::{TestQueryExt, TestWindowExt},
};
use std::{fs, path::Path, time::Duration};

fn settle(cx: &mut TestAppContext) {
    for _ in 0..20 {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[gpui::test]
fn tree_opens_ignored_files_and_refreshes_expanded_directories(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    fs::create_dir(root.join("vendor")).unwrap();
    fs::write(root.join(".gitignore"), ".env\nvendor/\n").unwrap();
    fs::write(root.join(".env"), "APP_NAME=Storm\n").unwrap();
    fs::write(root.join("vendor/library.php"), "<?php\n").unwrap();
    storm_editor::register_languages();
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui::init(cx);
        ProjectWorkspace::apply_theme(&storm_core::Settings::default(), cx);
    });
    let (window, workspace): (_, Entity<ProjectWorkspace>) = cx.update(|cx| {
        gpui::open_window(
            WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1100.), px(800.)),
                })),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    let store = storm_project::SessionStore::new(root.join("sessions"));
                    let writer = storm_project::SessionWriter::new(store.clone()).unwrap();
                    let mut workspace = ProjectWorkspace::new(
                        storm_core::Settings::default(),
                        None,
                        store,
                        writer,
                        window,
                        cx,
                    );
                    workspace.project = Some(storm_core::ProjectContext { root: root.clone() });
                    workspace.visible = true;
                    workspace.refresh_tree(cx);
                    workspace
                })
            },
        )
        .unwrap()
    });
    settle(cx);
    cx.read(|cx| {
        assert!(
            !workspace.read(cx).tree.entries.is_empty(),
            "Tree scan did not complete"
        );
        assert_eq!(
            *workspace.read(cx).tree_ignored,
            [".env", "vendor"].map(Into::into).into()
        );
    });
    window
        .update(cx, |_, w, cx| {
            w.activate_window();
            w.render_frame(cx);
            w.find_by_label(".env");
            w.click("tree-entry:vendor", cx);
        })
        .unwrap();
    settle(cx);
    cx.read(|cx| {
        assert!(
            workspace
                .read(cx)
                .tree_ignored
                .contains(Path::new("vendor/library.php"))
        );
    });
    window
        .update(cx, |_, w, cx| {
            w.render_frame(cx);
            w.find_by_label("library.php");
            w.click("tree-entry:vendor/library.php", cx);
        })
        .unwrap();
    settle(cx);
    cx.read(|cx| {
        assert_eq!(
            workspace.read(cx).document.as_ref().unwrap().read(cx).path,
            root.join("vendor/library.php")
        )
    });
    fs::write(root.join("vendor/new.php"), "<?php // external\n").unwrap();
    fs::write(root.join(".gitignore"), "vendor/\n").unwrap();
    window
        .update(cx, |_, w, cx| {
            workspace.update(cx, |workspace, cx| workspace.scan_disk(w, cx))
        })
        .unwrap();
    settle(cx);
    window
        .update(cx, |_, w, cx| {
            w.render_frame(cx);
            w.find_by_label("new.php");
            // Two rapid toggles must not apply the obsolete first scan.
            workspace.update(cx, |workspace, cx| {
                workspace.toggle_directory("vendor".into(), cx);
                workspace.toggle_directory("vendor".into(), cx);
            });
        })
        .unwrap();
    settle(cx);
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(!workspace.tree_ignored.contains(Path::new(".env")));
        assert!(workspace.tree_ignored.contains(Path::new("vendor/new.php")));
        assert!(
            workspace
                .tree
                .entries
                .iter()
                .any(|e| e.path == Path::new("vendor/new.php"))
        );
        assert!(
            !workspace
                .index
                .entries
                .iter()
                .any(|e| e.path.starts_with("vendor"))
        );
    });
    window
        .update(cx, |_, w, cx| {
            w.render_frame(cx);
            w.click("tree-entry:vendor", cx);
            w.click("tree-entry:.env", cx);
        })
        .unwrap();
    settle(cx);
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert_eq!(
            workspace.document.as_ref().unwrap().read(cx).path,
            root.join(".env")
        );
        assert!(
            !workspace
                .tree
                .entries
                .iter()
                .any(|e| e.path == Path::new("vendor/new.php"))
        );
    });
    workspace.update(cx, |workspace, cx| workspace.shutdown(cx));
}
