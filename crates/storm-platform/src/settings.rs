use std::{
    fs,
    io::{ErrorKind, Write},
    path::PathBuf,
    sync::mpsc,
    thread,
};

use anyhow::{Context, Result};
use storm_core::Settings;

#[derive(Clone)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn load(&self) -> Result<Settings> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Settings::default()),
            Err(error) => {
                return Err(error).with_context(|| format!("Cannot read {}", self.path.display()));
            }
        };
        let settings: Settings = serde_json::from_slice(&bytes)
            .with_context(|| format!("Invalid settings in {}", self.path.display()))?;
        settings.validate().map_err(anyhow::Error::msg)?;
        Ok(settings)
    }

    pub fn save(&self, settings: &Settings) -> Result<()> {
        settings.validate().map_err(anyhow::Error::msg)?;
        let parent = self.path.parent().context("Settings path has no parent")?;
        fs::create_dir_all(parent)?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut temporary, settings)?;
        temporary.write_all(b"\n")?;
        temporary.as_file().sync_all()?;
        temporary
            .persist(&self.path)
            .with_context(|| format!("Cannot replace {}", self.path.display()))?;
        Ok(())
    }
}

struct SaveRequest {
    settings: Settings,
    result: async_channel::Sender<Result<(), String>>,
}

/// One writer preserves submission order; dropping it drains pending saves before exit.
pub struct SettingsWriter {
    sender: Option<mpsc::Sender<SaveRequest>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl SettingsWriter {
    pub fn new(store: SettingsStore) -> Result<Self> {
        let (sender, receiver) = mpsc::channel::<SaveRequest>();
        let worker = thread::Builder::new()
            .name("storm-settings".into())
            .spawn(move || {
                for request in receiver {
                    let result = store
                        .save(&request.settings)
                        .map_err(|error| format!("{error:#}"));
                    if let Err(error) = &result {
                        tracing::error!(%error, "Settings save failed");
                    }
                    let _ = request.result.send_blocking(result);
                }
            })?;
        Ok(Self {
            sender: Some(sender),
            worker: Some(worker),
        })
    }

    pub fn save(&self, settings: Settings) -> async_channel::Receiver<Result<(), String>> {
        let (sender, receiver) = async_channel::bounded(1);
        if let Some(worker) = &self.sender {
            let _ = worker.send(SaveRequest {
                settings,
                result: sender,
            });
        }
        receiver
    }
}

impl Drop for SettingsWriter {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            tracing::error!("Settings worker panicked");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_partial_settings_use_defaults() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("settings.json");
        let store = SettingsStore::new(path.clone());
        assert_eq!(store.load()?, Settings::default());
        fs::write(path, r#"{"theme":"light"}"#)?;
        let settings = store.load()?;
        assert_eq!(settings.theme, storm_core::ThemePreference::Light);
        assert_eq!(settings.sidebar_width, Settings::default().sidebar_width);
        Ok(())
    }

    #[test]
    fn large_panels_round_trip_without_resetting_preferences() -> Result<()> {
        let root = tempfile::tempdir()?;
        let store = SettingsStore::new(root.path().join("settings.json"));
        let settings = Settings {
            sidebar_width: 1200,
            bottom_height: 900,
            ..Settings::default()
        };
        store.save(&settings)?;
        assert_eq!(store.load()?, settings);
        Ok(())
    }

    #[test]
    fn malformed_or_future_settings_are_not_overwritten() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("settings.json");
        let store = SettingsStore::new(path.clone());
        for content in [
            "{",
            r#"{"schema_version":2}"#,
            r#"{"font_size":0}"#,
            r#"{"typo":true}"#,
        ] {
            fs::write(&path, content)?;
            assert!(store.load().is_err());
            assert_eq!(fs::read_to_string(&path)?, content);
        }
        Ok(())
    }

    #[test]
    fn invalid_save_preserves_previous_configuration() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("settings.json");
        let store = SettingsStore::new(path.clone());
        store.save(&Settings::default())?;
        let original = fs::read(&path)?;
        let invalid = Settings {
            sidebar_width: 0,
            ..Settings::default()
        };
        assert!(store.save(&invalid).is_err());
        assert_eq!(fs::read(path)?, original);
        Ok(())
    }

    #[test]
    fn writer_preserves_order_and_drains_on_shutdown() -> Result<()> {
        let root = tempfile::tempdir()?;
        let store = SettingsStore::new(root.path().join("nested/settings.json"));
        let writer = SettingsWriter::new(store.clone())?;
        let mut receipts = Vec::new();
        for width in 200..240 {
            receipts.push(writer.save(Settings {
                sidebar_width: width,
                ..Settings::default()
            }));
        }
        drop(writer);
        for receipt in receipts {
            assert!(receipt.recv_blocking()?.is_ok());
        }
        assert_eq!(store.load()?.sidebar_width, 239);
        Ok(())
    }
}
