use super::{Location, ProjectWorkspace, location_rows, placement};
use gpui_kit::{
    self as gpui, AppContext, Bounds, Entity, Point, TestAppContext, WindowOptions,
    component::{ActiveTheme, WindowExt},
    point, px, size,
    test::{TestQueryExt, TestWindowExt},
};
use std::{fs, time::Duration};

#[test]
fn popup_fits_below_or_above_symbol_and_inside_narrow_window() {
    for (anchor, viewport, count) in [
        (
            Bounds::new(point(px(300.), px(150.)), size(px(10.), px(20.))),
            size(px(1280.), px(800.)),
            8,
        ),
        (
            Bounds::new(point(px(1200.), px(750.)), size(px(10.), px(20.))),
            size(px(1280.), px(800.)),
            1000,
        ),
        (
            Bounds::new(point(px(380.), px(100.)), size(px(10.), px(20.))),
            size(px(480.), px(320.)),
            8,
        ),
    ] {
        let (position, width, list_height) = placement(anchor, viewport, count);
        assert!(position.x >= px(8.) && position.y >= px(8.));
        assert!(position.x + width <= viewport.width - px(8.));
        let bottom = position.y + list_height + px(70.);
        assert!(bottom <= viewport.height - px(8.));
        assert!(position.y >= anchor.bottom() || bottom <= anchor.top());
    }
}

fn settle(cx: &mut TestAppContext) {
    for _ in 0..10 {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[gpui::test]
fn popup_filters_opens_correct_duplicate_filename_and_dismisses(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let source = "<?php\nfunction send() {}\nsend();\n";
    for folder in ["src", "tests"] {
        fs::create_dir(root.join(folder)).unwrap();
        fs::write(root.join(folder).join("call.php"), source).unwrap();
    }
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
                    // No restore task or language server: exercise the presentation of
                    // already validated LSP results through the actual workspace.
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
                    let document = workspace.add_document(
                        root.join("src/call.php"),
                        source.into(),
                        0,
                        window,
                        cx,
                    );
                    workspace.activate(document, Some((1, 9)), window, cx);
                    workspace
                })
            },
        )
        .unwrap()
    });
    settle(cx);
    let show = |cx: &mut TestAppContext| {
        window
            .update(cx, |_, w, cx| {
                w.activate_window();
                w.render_frame(cx);
                workspace.update(cx, |workspace, cx| {
                    let snapshots: Vec<_> = workspace
                        .tabs
                        .iter()
                        .map(|tab| tab.document.read(cx).snapshot(cx))
                        .collect();
                    let rows = location_rows(
                        vec![
                            Location {
                                path: root.join("src/call.php"),
                                position: (2, 0),
                            },
                            Location {
                                path: root.join("tests/call.php"),
                                position: (2, 0),
                            },
                        ],
                        &root,
                        &snapshots,
                        &cx.theme().highlight_theme,
                    );
                    let origin = workspace.navigation_location(cx).unwrap();
                    workspace.navigation_popup(
                        "Usages · send".into(),
                        rows,
                        origin,
                        snapshots,
                        workspace.navigation.revision,
                        w,
                        cx,
                    );
                });
                w.render_frame(cx);
                w.find_by_label("Close code locations");
                assert!(!w.has_active_dialog(cx));
            })
            .unwrap();
        settle(cx);
    };
    show(cx);
    window
        .update(cx, |_, w, cx| {
            let popup = workspace.read(cx).navigation.popup.clone().unwrap();
            popup
                .state
                .update(cx, |state, cx| state.set_query("tests/call.php", w, cx));
        })
        .unwrap();
    settle(cx);
    window
        .update(cx, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                workspace
                    .read(cx)
                    .navigation
                    .popup
                    .as_ref()
                    .unwrap()
                    .state
                    .read(cx)
                    .matched_count(),
                1
            );
            w.press("enter", cx);
        })
        .unwrap();
    for _ in 0..100 {
        settle(cx);
        if cx.read(|cx| {
            workspace.read(cx).document.as_ref().unwrap().read(cx).path
                == root.join("tests/call.php")
        }) {
            break;
        }
    }
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(workspace.navigation.popup.is_none());
        let document = workspace.document.as_ref().unwrap().read(cx);
        assert_eq!(document.path, root.join("tests/call.php"));
        assert_eq!(document.cursor(cx), (2, 0));
        assert!(workspace.navigation.can_back());
    });
    show(cx);
    window
        .update(cx, |_, w, cx| {
            let popup = workspace.read(cx).navigation.popup.clone().unwrap();
            popup
                .state
                .update(cx, |state, cx| state.set_query("send", w, cx));
            w.render_frame(cx);
            w.press("escape", cx);
        })
        .unwrap();
    settle(cx);
    cx.read(|cx| assert!(workspace.read(cx).navigation.popup.is_none()));
    show(cx);
    window
        .update(cx, |_, w, cx| {
            w.click("theme", cx);
        })
        .unwrap();
    settle(cx);
    cx.read(|cx| assert!(workspace.read(cx).navigation.popup.is_none()));
    show(cx);
    window
        .update(cx, |_, w, cx| {
            w.scroll(
                "theme",
                gpui::ScrollDelta::Pixels(point(px(0.), px(-20.))),
                cx,
            );
        })
        .unwrap();
    settle(cx);
    cx.read(|cx| assert!(workspace.read(cx).navigation.popup.is_none()));
    show(cx);
    window
        .update(cx, |_, w, cx| {
            let document = workspace.read(cx).document.clone().unwrap();
            let buffer = document.read(cx).buffer.clone();
            buffer.update(cx, |buffer, cx| {
                buffer.insert("// Changed while results were open\n", w, cx)
            });
        })
        .unwrap();
    settle(cx);
    window
        .update(cx, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find_by_label("Close code locations").is_none());
        })
        .unwrap();
}

#[test]
fn snippets_keep_php_context_unicode_and_theme_colors() {
    use gpui_kit::component::highlighter::HighlightTheme;
    storm_editor::register_languages();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("call.php");
    let source =
        "<?php\n/*\n    $mailer->send('comment');\n*/\n    /* 😀 */ $mailer->send('message');\n";
    fs::write(&path, source).unwrap();
    let theme: HighlightTheme = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../storm-editor/assets/themes/darcula-contrast.json"
    )))
    .unwrap();
    let rows = location_rows(
        vec![
            Location {
                path: path.clone(),
                position: (2, 4),
            },
            Location {
                path,
                position: (4, 17),
            },
        ],
        &root,
        &[],
        &theme,
    );
    assert_eq!(rows.len(), 2);
    for (row, expected) in [(&rows[0], 0x808080), (&rows[1], 0xffc66d)] {
        let offset = row.snippet.find("send").unwrap();
        let color = row
            .highlights
            .iter()
            .find(|(range, _)| range.contains(&offset))
            .unwrap()
            .1
            .color;
        assert_eq!(color, Some(gpui::rgb(expected).into()));
        assert!(
            row.highlights
                .iter()
                .all(|(range, _)| row.snippet.get(range.clone()).is_some())
        );
    }
    assert!(rows[1].snippet.contains('😀'));
}
