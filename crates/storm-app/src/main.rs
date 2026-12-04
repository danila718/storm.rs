mod app_assets;
mod app_shell;
mod commands;
mod completion;
mod git_view;
mod logging;
mod terminal_panel;
mod terminal_view;
mod theme;
mod updater;
mod workspace;

use anyhow::{Result, bail};
use app_assets::AppAssets;
use app_shell::{AppShell, Startup};
use gpui_kit::*;
use std::{cell::RefCell, path::PathBuf, rc::Rc};
use storm_platform::{AppPaths, SettingsStore, SettingsWriter};
use workspace::ProjectWorkspace;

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
            "storm [PROJECT_DIRECTORY]\n\n--check-config  Validate settings without opening a window\n--check-tools   Report tool availability without opening a window\n--version       Print version\n\nSTORM_DATA_DIR  Override settings and log directory"
        );
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "--version") {
        println!("storm {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let check_config = args.len() == 1 && args[0] == "--check-config";
    let check_tools = args.len() == 1 && args[0] == "--check-tools";
    if args.len() > 1
        || (!check_config
            && !check_tools
            && args
                .first()
                .is_some_and(|arg| arg.to_string_lossy().starts_with('-')))
    {
        bail!("Usage: storm [PROJECT_DIRECTORY] or storm --help");
    }
    let paths = AppPaths::discover()?;
    let _log_guard = logging::init(&paths.logs)?;
    if check_tools {
        return report_tools(&paths);
    }
    let result = run_application(paths, args.first().map(PathBuf::from), check_config);
    if let Err(error) = &result {
        tracing::error!(error = %format!("{error:#}"), "Startup failed");
    }
    result
}

fn report_tools(paths: &AppPaths) -> Result<()> {
    let settings = SettingsStore::new(paths.settings.clone()).load()?;
    let tools = storm_lsp::Tools::from_settings(&settings);
    for (name, path) in [
        ("Git", PathBuf::from("git")),
        ("PHP", tools.php),
        ("Rust", PathBuf::from("rustc")),
        ("Cargo", PathBuf::from("cargo")),
        ("rust-analyzer", tools.rust_analyzer),
    ] {
        match storm_platform::process::capture(
            path.as_os_str(),
            &["--version".as_ref()],
            &std::env::temp_dir(),
        ) {
            Ok(output) if output.code == Some(0) => println!(
                "{name}: {}",
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .next()
                    .unwrap_or("available")
            ),
            Ok(output) => println!(
                "{name}: unavailable ({}) — {}",
                path.display(),
                String::from_utf8_lossy(&output.stderr)
                    .lines()
                    .next()
                    .unwrap_or("failed")
            ),
            Err(error) => println!("{name}: unavailable ({}) — {error:#}", path.display()),
        }
    }
    println!(
        "Phpactor: {} (checked when starting the PHP profile)",
        tools.phpactor.display()
    );
    println!(
        "Laravel LSP: {} (checked when starting the Laravel profile)",
        tools.laravel.display()
    );
    Ok(())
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
    let session_writer = storm_project::SessionWriter::new(session_store.clone())?;
    let manifest =
        storm_project::WorkspaceStore::new(paths.settings.with_file_name("workspace.json"));
    let manifest_writer = storm_project::WorkspaceWriter::new(manifest.clone())?;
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
        ProjectWorkspace::apply_theme(&settings, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1280.), px(800.)),
                cx,
            ))),
            window_min_size: Some(size(px(820.), px(540.))),
            titlebar: Some(TitlebarOptions {
                title: Some("storm.rs".into()),
                traffic_light_position: Some(point(px(9.), px(13.))),
                ..component::TitleBar::title_bar_options()
            }),
            ..component::TitleBar::window_options()
        };
        match open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                AppShell::new(
                    Startup {
                        settings,
                        settings_writer: writer,
                        sessions: session_store,
                        checkpoints: session_writer,
                        manifest,
                        manifest_writer,
                        requested: project_path,
                    },
                    window,
                    cx,
                )
            })
        }) {
            Ok((handle, view)) => {
                let guard = view.downgrade();
                let _ = handle.update(cx, |_, window, cx| {
                    window.on_window_should_close(cx, move |window, cx| {
                        guard
                            .update(cx, |this, cx| {
                                this.request_quit(window, cx);
                                false
                            })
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
