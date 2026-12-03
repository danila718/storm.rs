use anyhow::Result;
use notify::{EventKind, RecursiveMode, Watcher};
use std::path::Path;

pub struct ProjectWatcher {
    _watcher: notify::RecommendedWatcher,
    pub events: async_channel::Receiver<()>,
}

impl ProjectWatcher {
    pub fn new(root: &Path) -> Result<Self> {
        let base = root.to_path_buf();
        let (sender, events) = async_channel::bounded(1);
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let relevant = match event {
                    Ok(event) => {
                        !matches!(event.kind, EventKind::Access(_))
                            && event
                                .paths
                                .iter()
                                .any(|p| p.strip_prefix(&base).is_ok_and(|p| !crate::excluded(p)))
                    }
                    Err(_) => true, // A backend overflow requires a full rescan as well.
                };
                if relevant {
                    let _ = sender.try_send(());
                }
            })?;
        watcher.watch(root, RecursiveMode::Recursive)?;
        Ok(Self {
            _watcher: watcher,
            events,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn watcher_detects_atomic_save_and_rename() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let watcher = ProjectWatcher::new(&root)?;
        let file = crate::create_file(&root, Path::new("watch.php"), "first")?;
        crate::save_file(&file.path, "first", "second")?;
        crate::rename_file(&root, &file.path, Path::new("renamed.php"))?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while watcher.events.try_recv().is_err() {
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "Filesystem notification did not arrive"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let index = crate::FileIndex::scan(&root);
        assert!(
            index
                .entries
                .iter()
                .any(|entry| entry.path == Path::new("renamed.php"))
        );
        assert!(
            !index
                .entries
                .iter()
                .any(|entry| entry.path == Path::new("watch.php"))
        );
        Ok(())
    }
}
