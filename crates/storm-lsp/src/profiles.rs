//! Built-in language profiles. Transport and the UI do not launch language-specific commands.
use crate::Client;
use anyhow::Result;
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    process::Command,
};
use storm_core::Settings;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Profile {
    Php,
    Laravel,
    Rust,
}

pub struct Tools {
    pub php: PathBuf,
    pub phpactor: PathBuf,
    pub laravel: PathBuf,
    pub rust_analyzer: PathBuf,
}
impl Tools {
    pub fn from_settings(settings: &Settings) -> Self {
        fn path(setting: &Option<PathBuf>, env: &str, fallback: &str) -> PathBuf {
            setting
                .clone()
                .or_else(|| std::env::var_os(env).map(Into::into))
                .unwrap_or_else(|| fallback.into())
        }
        Self {
            php: path(&settings.php_executable, "STORM_PHP", "php"),
            phpactor: path(&settings.phpactor_executable, "STORM_PHPACTOR", "phpactor"),
            laravel: path(
                &settings.laravel_lsp_executable,
                "STORM_LARAVEL_LSP",
                "laravel-lsp",
            ),
            rust_analyzer: path(
                &settings.rust_analyzer_executable,
                "STORM_RUST_ANALYZER",
                "rust-analyzer",
            ),
        }
    }
}

impl Profile {
    pub fn detect(root: &Path, open_files: &[PathBuf]) -> Vec<Self> {
        let files: Vec<_> = std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .chain(open_files.iter().cloned())
            .collect();
        let has_extension = |extension| {
            files
                .iter()
                .any(|path| path.extension().is_some_and(|ext| ext == extension))
        };
        let laravel = root.join("artisan").is_file();
        let mut profiles = vec![];
        if laravel || root.join("composer.json").is_file() || has_extension("php") {
            profiles.push(Self::Php);
        }
        if laravel {
            profiles.push(Self::Laravel);
        }
        if root.join("Cargo.toml").is_file()
            || root.join("rust-project.json").is_file()
            || has_extension("rs")
        {
            profiles.push(Self::Rust);
        }
        profiles
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Php => "Phpactor",
            Self::Laravel => "Laravel",
            Self::Rust => "rust-analyzer",
        }
    }
    pub fn languages(self) -> &'static [&'static str] {
        match self {
            Self::Php => &["php"],
            Self::Laravel => &["php", "blade"],
            Self::Rust => &["rust"],
        }
    }
    pub fn start(self, root: &Path, tools: &Tools) -> Result<Client> {
        match self {
            Self::Php => Client::start(root, &tools.php, &tools.phpactor),
            Self::Laravel => {
                let mut command = if tools.laravel.extension().is_some_and(|s| s == "phar") {
                    let mut command = Command::new(&tools.php);
                    command.arg(&tools.laravel);
                    command
                } else {
                    Command::new(&tools.laravel)
                };
                command.arg("--no-ansi");
                Client::spawn(
                    root,
                    command,
                    json!({"phpCommand":[tools.php],"pestGenerateDocBlocks":false}),
                )
            }
            Self::Rust => Client::spawn(
                root,
                Command::new(&tools.rust_analyzer),
                json!({
                    "cargo": {"buildScripts": {"enable": true}},
                    "procMacro": {"enable": true},
                    "checkOnSave": true,
                    "check": {"command": "check"}
                }),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profiles_follow_project_markers_and_open_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        assert!(Profile::detect(root, &[]).is_empty());
        std::fs::write(root.join("Cargo.toml"), "")?;
        assert_eq!(Profile::detect(root, &[]), [Profile::Rust]);
        // A PHP fixture in a Rust workspace must not start PHP servers by itself.
        std::fs::create_dir(root.join("fixtures"))?;
        std::fs::write(root.join("fixtures/example.php"), "")?;
        assert_eq!(Profile::detect(root, &[]), [Profile::Rust]);
        assert_eq!(
            Profile::detect(root, &[root.join("fixtures/example.php")]),
            [Profile::Php, Profile::Rust]
        );
        std::fs::write(root.join("artisan"), "")?;
        assert_eq!(
            Profile::detect(root, &[]),
            [Profile::Php, Profile::Laravel, Profile::Rust]
        );
        Ok(())
    }
}
