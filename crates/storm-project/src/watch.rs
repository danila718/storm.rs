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
