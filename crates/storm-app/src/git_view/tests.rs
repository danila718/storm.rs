use super::{GitChanges, GitEvent, GitView, Selection};
use gpui_kit::{
    self as gpui, AppContext, Entity, SharedString, TestAppContext, WindowOptions,
    test::{TestQueryExt, TestWindowExt},
};
use std::{fs, path::Path, process::Command, time::Duration};
use storm_git::{Area, Operation};

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn settle(cx: &mut TestAppContext, view: &Entity<GitView>) {
    for _ in 0..3000 {
        cx.run_until_parked();
        if cx.read(|cx| !view.read(cx).reading && !view.read(cx).pending) {
            return;
        }
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("Git UI did not settle");
}

#[gpui::test]
fn checkboxes_preserve_partial_index_and_commit_only_selected_files(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for folder in ["a", "b"] {
        fs::create_dir(root.join(folder)).unwrap();
        fs::write(root.join(folder).join("shared.php"), "<?php\n// original\n").unwrap();
    }
    git(&root, &["init", "-b", "master"]);
    git(&root, &["config", "user.name", "Storm Test"]);
    git(&root, &["config", "user.email", "test@example.com"]);
    git(&root, &["config", "commit.gpgsign", "false"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "Initial"]);
    fs::write(root.join("a/shared.php"), "<?php\n// selected\n").unwrap();
    git(&root, &["add", "a/shared.php"]);
    fs::write(
        root.join("a/shared.php"),
        "<?php\n// selected\n// remaining\n",
    )
    .unwrap();
    fs::write(root.join("b/shared.php"), "<?php\n// other\n").unwrap();
    fs::write(root.join("new.txt"), "new file\n").unwrap();

    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui::init(cx);
        crate::workspace::ProjectWorkspace::apply_theme(&storm_core::Settings::default(), cx);
    });
    let (window, panel) = cx.update(|cx| {
        gpui::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                let view = cx.new(|cx| GitView::new(root.clone(), window, cx));
                view.update(cx, |view, _| view.visible = false);
                // Exercise the real operations emitted by the UI. The application adds
                // dirty-buffer coordination before executing this same request.
                let subscription = cx.subscribe_in(&view, window, |_, view, event, window, cx| {
                    if let GitEvent::Run(request) = event {
                        let result = request
                            .repository
                            .execute(&request.operation, &request.stamp);
                        assert!(result.is_ok(), "{result:?}");
                        view.update(cx, |view, cx| {
                            view.finish(
                                result.map_err(|error| error.to_string()),
                                matches!(request.operation, Operation::Commit(_)),
                                window,
                                cx,
                            )
                        });
                    }
                });
                view.update(cx, |view, _| view._subscriptions.push(subscription));
                GitChanges::new(view, cx)
            })
        })
        .unwrap()
    });
    let view = cx.read(|cx| panel.read(cx).git.clone());
    settle(cx, &view);
    window
        .update(cx, |_, w, cx| {
            w.activate_window();
            w.render_frame(cx);
            assert_eq!(
                w.find_all_by_label("Include a/shared.php in commit").len(),
                1
            );
            assert_eq!(
                w.find_all_by_label("Include b/shared.php in commit").len(),
                1
            );
            assert_eq!(
                w.find_by_label("Include a/shared.php in commit")
                    .indeterminate(),
                Some(true)
            );
            assert_eq!(
                w.find_by_label("Include b/shared.php in commit").checked(),
                Some(false)
            );
            assert!(w.try_find_by_label("Include new.txt in commit").is_none());
            // A partially staged file is kept intact just by opening Changes.
            let change = &view.read(cx).report.changes[0];
            assert!(change.staged() && change.unstaged());
            w.click(SharedString::from("git-change:a/shared.php"), cx);
        })
        .unwrap();
    settle(cx, &view);
    assert_eq!(
        git(&root, &["show", ":a/shared.php"]),
        "<?php\n// selected\n"
    );

    for (id, expected_area) in [
        ("git-check:a/shared.php", Area::Index), // mixed -> all changes selected
        ("git-check:a/shared.php", Area::Worktree), // checked -> excluded
        ("git-check:a/shared.php", Area::Index),
    ] {
        window
            .update(cx, |_, w, cx| {
                w.render_frame(cx);
                w.click(SharedString::from(id), cx);
            })
            .unwrap();
        settle(cx, &view);
        cx.read(|cx| assert!(matches!(
            &view.read(cx).selected,
            Some(Selection::File(path, area)) if path == Path::new("a/shared.php") && *area == expected_area
        )));
    }
    // Same basenames have independent controls, and checkboxes never open a diff.
    for _ in 0..2 {
        window
            .update(cx, |_, w, cx| {
                w.render_frame(cx);
                w.click(SharedString::from("git-check:b/shared.php"), cx);
            })
            .unwrap();
        settle(cx, &view);
        cx.read(|cx| {
            assert!(matches!(&view.read(cx).selected,
            Some(Selection::File(path, _)) if path == Path::new("a/shared.php")))
        });
    }
    window
        .update(cx, |_, w, cx| {
            w.render_frame(cx);
            w.click("git-untracked-toggle", cx);
            w.render_frame(cx);
            w.find_by_label("Include new.txt in commit");
            w.click(SharedString::from("git-check:new.txt"), cx);
        })
        .unwrap();
    settle(cx, &view);
    window
        .update(cx, |_, w, cx| {
            view.read(cx)
                .commit
                .clone()
                .update(cx, |state, cx| state.set_value("Selected files", w, cx));
            w.render_frame(cx);
            w.find_by_label("Commit selected (2)");
            w.click("git-commit", cx);
        })
        .unwrap();
    settle(cx, &view);
    assert_eq!(
        git(
            &root,
            &["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD"]
        ),
        "a/shared.php\nnew.txt\n"
    );
    assert_eq!(
        git(&root, &["show", "HEAD:a/shared.php"]),
        "<?php\n// selected\n// remaining\n"
    );
    assert_eq!(
        git(&root, &["show", "HEAD:b/shared.php"]),
        "<?php\n// original\n"
    );
    assert_eq!(git(&root, &["diff", "--name-only"]), "b/shared.php\n");
    assert_eq!(
        fs::read_to_string(root.join("b/shared.php")).unwrap(),
        "<?php\n// other\n"
    );
}
