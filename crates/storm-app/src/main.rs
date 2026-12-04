mod app_assets;
mod commands;
mod completion;
mod git_view;
mod logging;
mod terminal_panel;
mod terminal_view;
mod theme;
mod workspace;

use anyhow::{Result, bail};
use app_assets::AppAssets;
use gpui_kit::*;
use std::{cell::RefCell, path::PathBuf, rc::Rc};
use storm_platform::{AppPaths, SettingsStore, SettingsWriter};
use workspace::Workspace;

fn main() {
    if let Err(error) = run() {
        eprintln!("storm: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    storm_editor::register_languages();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "--help") {
        println!(
            "storm [PROJECT_DIRECTORY]\n\n--check-config  Validate settings without opening a window\n--version       Print version\n\nSTORM_DATA_DIR  Override settings and log directory"
        );
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "--version") {
        println!("storm {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let check_config = args.len() == 1 && args[0] == "--check-config";
    if args.len() > 1
        || (!check_config
            && args
                .first()
                .is_some_and(|arg| arg.to_string_lossy().starts_with('-')))
    {
        bail!("Usage: storm [PROJECT_DIRECTORY] or storm --help");
    }
    let paths = AppPaths::discover()?;
    let _log_guard = logging::init(&paths.logs)?;
    let result = run_application(paths, args.first().map(PathBuf::from), check_config);
    if let Err(error) = &result {
        tracing::error!(error = %format!("{error:#}"), "Startup failed");
    }
    result
}

fn run_application(
    paths: AppPaths,
    project_path: Option<PathBuf>,
    check_config: bool,
) -> Result<()> {
    let store = SettingsStore::new(paths.settings.clone());
    let settings = store.load()?;
    commands::validate(&settings)?;
    if check_config {
        println!("Settings are valid: {}", paths.settings.display());
        return Ok(());
    }
    let session_store = storm_project::SessionStore::new(paths.settings.with_file_name("sessions"));
    let project_path = match project_path {
        Some(path) => Some(path),
        None => session_store.last_project()?.filter(|path| path.is_dir()),
    };
    let session_writer = storm_project::SessionWriter::new(session_store.clone())?;
    let project = project_path
        .map(|path| storm_project::open_project(&path))
        .transpose()?;
    let writer = SettingsWriter::new(store)?;
    let startup_error = Rc::new(RefCell::new(None));
    let error = startup_error.clone();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), settings = %paths.settings.display(), "Starting storm.rs");
    application().with_assets(AppAssets).run(move |cx| {
        init(cx);
        if let Err(failure) = commands::bind(&settings, cx) {
            *error.borrow_mut() = Some(failure);
            cx.quit();
            return;
        }
        Workspace::apply_theme(&settings, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1280.), px(800.)),
                cx,
            ))),
            window_min_size: Some(size(px(820.), px(540.))),
            titlebar: Some(TitlebarOptions {
                title: Some("storm.rs".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        match open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                Workspace::new(
                    settings,
                    writer,
                    project,
                    session_store,
                    session_writer,
                    window,
                    cx,
                )
            })
        }) {
            Ok((handle, view)) => {
                let guard = view.downgrade();
                let _ = handle.update(cx, |_, window, cx| {
                    window.on_window_should_close(cx, move |_, cx| {
                        guard
                            .update(cx, |this, cx| this.can_close(cx))
                            .unwrap_or(true)
                    });
                });
                commands::register(&view, cx);
                cx.on_window_closed(|cx, _| {
                    if cx.windows().is_empty() {
                        cx.quit();
                    }
                })
                .detach();
                cx.activate(true);
                tracing::info!("Main window opened");
            }
            Err(failure) => {
                *error.borrow_mut() = Some(failure.context("Cannot open the main window"));
                cx.quit();
            }
        }
    });
    let error = startup_error.borrow_mut().take();
    if let Some(error) = error {
        return Err(error);
    }
    tracing::info!("Application stopped");
    Ok(())
}
