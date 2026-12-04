//! Filesystem locations and ordered settings persistence, independent of GPUI.
mod environment;
pub use environment::{configure_tool, tool_path};

pub mod process;
mod settings;

pub use settings::{SettingsStore, SettingsWriter};

use anyhow::{Context, Result};
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct AppPaths {
    pub settings: PathBuf,
    pub logs: PathBuf,
}

impl AppPaths {
    pub fn discover() -> Result<Self> {
        if let Some(root) = std::env::var_os("STORM_DATA_DIR") {
            let root = PathBuf::from(root);
            anyhow::ensure!(
                root.is_absolute(),
                "STORM_DATA_DIR must be an absolute path"
            );
            return Ok(Self {
                settings: root.join("settings.json"),
                logs: root.join("logs"),
            });
        }
        let config =
            dirs::config_dir().context("Cannot locate the user configuration directory")?;
        #[cfg(target_os = "macos")]
        let logs = dirs::home_dir()
            .context("Cannot locate the home directory")?
            .join("Library/Logs/storm");
        #[cfg(not(target_os = "macos"))]
        let logs = dirs::data_local_dir()
            .context("Cannot locate the data directory")?
            .join("storm/logs");
        Ok(Self {
            settings: config.join("storm/settings.json"),
            logs,
        })
    }
}
