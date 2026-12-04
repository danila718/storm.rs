//! A common PATH for Finder, LSP, Git and PTY children; never mutates process globals.
use std::{ffi::OsString, path::PathBuf, process::Command};

pub fn tool_path() -> OsString {
    let mut paths: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    let cargo = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".cargo")));
    let additions = cargo.into_iter().map(|path| path.join("bin")).chain(
        [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/bin",
            "/bin",
            "/usr/sbin",
            "/sbin",
        ]
        .into_iter()
        .map(PathBuf::from),
    );
    for path in additions {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    std::env::join_paths(paths).unwrap_or_default()
}

pub fn configure_tool(command: &mut Command) {
    command.env("PATH", tool_path());
}
