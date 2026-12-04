//! Window-level state. Project checkpoints must never change this manifest.
use crate::SessionStore;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    path::PathBuf,
    sync::mpsc,
    thread,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceSession {
    pub schema: u32,
    pub open: Vec<PathBuf>,
    pub active: Option<PathBuf>,
    pub recent: Vec<PathBuf>,
}
impl Default for WorkspaceSession {
    fn default() -> Self {
        Self {
            schema: 1,
            open: vec![],
            active: None,
            recent: vec![],
        }
    }
}
impl WorkspaceSession {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema == 1,
            "Unsupported workspace schema; original preserved"
        );
        ensure!(
            self.open.len() <= 100 && self.recent.len() <= 20,
            "Workspace list exceeds limits"
        );
        for list in [&self.open, &self.recent] {
            let mut seen = BTreeSet::new();
            for path in list {
                ensure!(
                    path.is_absolute()
                        && !path
                            .components()
                            .any(|c| matches!(c, std::path::Component::ParentDir)),
                    "Invalid project root"
                );
                ensure!(seen.insert(path), "Duplicate project root");
            }
        }
        ensure!(
            match &self.active {
                Some(path) => self.open.contains(path),
                None => self.open.is_empty(),
            },
            "Invalid active project"
        );
        Ok(())
    }
    pub fn opened(&mut self, root: PathBuf) {
        if !self.open.contains(&root) {
            self.open.push(root.clone());
        }
        self.active = Some(root.clone());
        self.recent.retain(|p| p != &root);
        self.recent.insert(0, root);
        self.recent.truncate(20);
    }
    pub fn closed(&mut self, root: &std::path::Path) {
        if let Some(index) = self.open.iter().position(|p| p == root) {
            self.open.remove(index);
            if self.active.as_deref() == Some(root) {
                self.active = self
                    .open
                    .get(index.min(self.open.len().saturating_sub(1)))
                    .cloned();
            }
        }
    }
}

#[derive(Clone)]
pub struct WorkspaceStore {
    path: PathBuf,
}
impl WorkspaceStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
    pub fn load(&self) -> Result<Option<WorkspaceSession>> {
        let file = match fs::File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let mut bytes = vec![];
        file.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 1024 * 1024,
            "Workspace manifest exceeds 1 MiB"
        );
        let session: WorkspaceSession = serde_json::from_slice(&bytes)
            .context("Invalid workspace manifest; original preserved")?;
        session.validate()?;
        Ok(Some(session))
    }
    pub fn load_or_migrate(&self, projects: &SessionStore) -> Result<WorkspaceSession> {
        if let Some(manifest) = self.load()? {
            return Ok(manifest);
        }
        let mut manifest = WorkspaceSession::default();
        if let Some(root) = projects.last_project()? {
            manifest.opened(root);
        }
        manifest.validate()?;
        Ok(manifest)
    }
    pub fn save(&self, session: &WorkspaceSession) -> Result<()> {
        session.validate()?;
        // Never replace a corrupted or newer schema, including an external edit.
        self.load()?;
        let directory = self
            .path
            .parent()
            .context("Workspace manifest has no parent")?;
        fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        file.write_all(&serde_json::to_vec_pretty(session)?)?;
        file.as_file().sync_all()?;
        file.persist(&self.path)?;
        Ok(())
    }
}

struct WriteRequest {
    session: WorkspaceSession,
    receipt: async_channel::Sender<Result<(), String>>,
}
pub struct WorkspaceWriter {
    sender: Option<mpsc::Sender<WriteRequest>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl WorkspaceWriter {
    pub fn new(store: WorkspaceStore) -> Result<Self> {
        let (sender, receiver) = mpsc::channel::<WriteRequest>();
        let worker = thread::Builder::new()
            .name("storm-workspace".into())
            .spawn(move || {
                for request in receiver {
                    let result = store.save(&request.session).map_err(|e| format!("{e:#}"));
                    let _ = request.receipt.send_blocking(result);
                }
            })?;
        Ok(Self {
            sender: Some(sender),
            worker: Some(worker),
        })
    }
    pub fn save(&self, session: WorkspaceSession) -> async_channel::Receiver<Result<(), String>> {
        let (receipt, result) = async_channel::bounded(1);
        if let Some(sender) = &self.sender {
            let _ = sender.send(WriteRequest { session, receipt });
        }
        result
    }
}
impl Drop for WorkspaceWriter {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_empty_manifest_wins_over_legacy_and_project_checkpoints() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let sessions = SessionStore::new(root.join("sessions"));
        fs::create_dir(root.join("sessions"))?;
        fs::write(
            root.join("sessions/last-project.json"),
            serde_json::to_vec(&root)?,
        )?;
        let store = WorkspaceStore::new(root.join("workspace.json"));
        assert_eq!(store.load_or_migrate(&sessions)?.active, Some(root.clone()));
        store.save(&WorkspaceSession::default())?;
        sessions.save(&crate::Session {
            schema: 2,
            root: root.clone(),
            documents: vec![],
            active: [None, None],
            active_group: 0,
            split: false,
            split_sizes: None,
            panels: None,
        })?;
        assert!(store.load_or_migrate(&sessions)?.open.is_empty());
        assert_eq!(sessions.last_project()?, Some(root));
        Ok(())
    }
    #[test]
    fn recents_are_bounded_and_close_preserves_order_and_active_neighbor() -> Result<()> {
        let mut session = WorkspaceSession::default();
        for n in 0..25 {
            session.opened(PathBuf::from(format!("/project/{n}")));
        }
        assert_eq!(session.recent.len(), 20);
        session.opened("/project/10".into());
        assert_eq!(session.open.len(), 25);
        session.closed(std::path::Path::new("/project/2"));
        assert_eq!(
            session.active.as_deref(),
            Some(std::path::Path::new("/project/10"))
        );
        session.closed(std::path::Path::new("/project/10"));
        assert_eq!(
            session.active.as_deref(),
            Some(std::path::Path::new("/project/11"))
        );
        assert_eq!(session.recent[0], PathBuf::from("/project/10"));
        session.validate()?;
        Ok(())
    }
    #[test]
    fn ordered_writes_and_failures_preserve_last_manifest() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.json");
        let store = WorkspaceStore::new(path.clone());
        let writer = WorkspaceWriter::new(store.clone())?;
        let mut session = WorkspaceSession::default();
        session.opened("/one".into());
        let first = writer.save(session);
        let last = writer.save(WorkspaceSession::default());
        drop(writer);
        assert!(first.recv_blocking()?.is_ok());
        assert!(last.recv_blocking()?.is_ok());
        assert!(store.load()?.unwrap().open.is_empty());
        for bytes in [
            b"{broken".as_slice(),
            br#"{"schema":99,"open":[],"active":null,"recent":[]}"#,
        ] {
            fs::write(&path, bytes)?;
            assert!(store.save(&WorkspaceSession::default()).is_err());
            assert_eq!(fs::read(&path)?, bytes);
        }
        Ok(())
    }
}
