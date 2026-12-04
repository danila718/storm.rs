use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedDocument {
    pub path: PathBuf,
    pub group: usize,
    pub cursor: (u32, u32),
    /// Both fields are present for a dirty document, including an externally deleted file.
    pub draft: Option<String>,
    pub baseline: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub schema: u32,
    pub root: PathBuf,
    pub documents: Vec<SavedDocument>,
    pub active: [Option<PathBuf>; 2],
    pub active_group: usize,
    pub split: bool,
    #[serde(default)]
    pub split_sizes: Option<[f32; 2]>,
    #[serde(default)]
    pub panels: Option<storm_core::PanelSettings>,
}
impl Session {
    pub fn validate(&self) -> Result<()> {
        ensure!(matches!(self.schema, 1 | 2), "Unsupported session schema");
        if let Some(panels) = &self.panels {
            panels.validate().map_err(anyhow::Error::msg)?;
        }
        ensure!(self.root.is_absolute(), "Session root must be absolute");
        ensure!(
            self.active_group < 2 && self.documents.len() <= 256,
            "Invalid session layout"
        );
        ensure!(
            self.split
                || (self.active_group == 0
                    && self.active[1].is_none()
                    && self.documents.iter().all(|doc| doc.group == 0)),
            "Hidden editor group in session"
        );
        ensure!(
            self.split_sizes.is_none_or(|sizes| sizes
                .into_iter()
                .all(|size| size.is_finite() && size > 0. && size <= 10000.)),
            "Invalid editor group sizes"
        );
        let mut paths = BTreeSet::new();
        for doc in &self.documents {
            ensure!(
                !doc.path.as_os_str().is_empty()
                    && doc
                        .path
                        .components()
                        .all(|c| matches!(c, std::path::Component::Normal(_))),
                "Invalid document path"
            );
            ensure!(
                doc.group < 2 && paths.insert(&doc.path),
                "Duplicate document or invalid group"
            );
            ensure!(
                doc.draft.is_some() == doc.baseline.is_some(),
                "Incomplete recovery document"
            );
        }
        for (group, path) in self.active.iter().enumerate() {
            if let Some(path) = path {
                ensure!(
                    self.documents
                        .iter()
                        .any(|d| d.path == *path && d.group == group),
                    "Invalid active document"
                );
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct SessionStore {
    directory: PathBuf,
}
impl SessionStore {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }
    fn path(&self, root: &Path) -> PathBuf {
        let digest = Sha256::digest(root.as_os_str().as_encoded_bytes());
        self.directory.join(format!("{digest:x}.json"))
    }
    pub fn last_project(&self) -> Result<Option<PathBuf>> {
        match fs::read(self.directory.join("last-project.json")) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
    pub fn load(&self, root: &Path) -> Result<Option<Session>> {
        let file = match fs::File::open(self.path(root)) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut bytes = Vec::new();
        file.take(128 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 128 * 1024 * 1024,
            "Recovery session exceeds 128 MiB"
        );
        let session: Session = serde_json::from_slice(&bytes)
            .context("Invalid recovery session; original file preserved")?;
        session.validate()?;
        ensure!(session.root == root, "Session project mismatch");
        Ok(Some(session))
    }
    pub fn save(&self, session: &Session) -> Result<()> {
        session.validate()?;
        let bytes = serde_json::to_vec(session)?;
        ensure!(
            bytes.len() <= 128 * 1024 * 1024,
            "Recovery session exceeds 128 MiB; save documents to disk"
        );
        fs::create_dir_all(&self.directory)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.directory, fs::Permissions::from_mode(0o700))?;
        }
        self.atomic_write(&self.path(&session.root), &bytes)
    }
    fn atomic_write(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.directory)?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }
}

struct Request {
    session: Session,
    receipt: async_channel::Sender<Result<(), String>>,
}
#[derive(Clone)]
pub struct SessionWriter(Arc<WriterInner>);
struct WriterInner {
    sender: Option<mpsc::Sender<Request>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl SessionWriter {
    pub fn new(store: SessionStore) -> Result<Self> {
        let (sender, receiver) = mpsc::channel::<Request>();
        let worker = thread::Builder::new()
            .name("storm-recovery".into())
            .spawn(move || {
                for request in receiver {
                    let result = store.save(&request.session).map_err(|e| format!("{e:#}"));
                    let _ = request.receipt.send_blocking(result);
                }
            })?;
        Ok(Self(Arc::new(WriterInner {
            sender: Some(sender),
            worker: Some(worker),
        })))
    }
    pub fn save(&self, session: Session) -> async_channel::Receiver<Result<(), String>> {
        let (receipt, result) = async_channel::bounded(1);
        if let Some(sender) = &self.0.sender {
            let _ = sender.send(Request { session, receipt });
        }
        result
    }
}
impl Drop for WriterInner {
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
    fn recovery_is_ordered_private_and_isolated_between_projects() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = SessionStore::new(dir.path().join("sessions"));
        let root = dir.path().canonicalize()?;
        let mut session = Session {
            schema: 1,
            root: root.clone(),
            documents: vec![SavedDocument {
                path: "test.php".into(),
                group: 0,
                cursor: (2, 3),
                draft: Some("unsaved 😀".into()),
                baseline: Some("disk".into()),
            }],
            active: [Some("test.php".into()), None],
            active_group: 0,
            split: false,
            split_sizes: None,
            panels: None,
        };
        let writer = SessionWriter::new(store.clone())?;
        let a = writer.save(session.clone());
        session.documents[0].draft = Some("newest".into());
        let b = writer.save(session.clone());
        drop(writer);
        assert!(a.recv_blocking()?.is_ok());
        assert!(b.recv_blocking()?.is_ok());
        assert_eq!(
            store.load(&root)?.unwrap().documents[0].draft.as_deref(),
            Some("newest")
        );
        assert!(store.load(&root.join("another"))?.is_none());
        // Handles share one ordered worker; saving another project does not
        // change the first project's drafts or the window's active project.
        let writer = SessionWriter::new(store.clone())?;
        let handle = writer.clone();
        session.schema = 2;
        session.root = root.join("another");
        session.panels = Some(storm_core::Settings::default().panels());
        let receipt = handle.save(session.clone());
        drop(writer);
        assert!(receipt.recv_blocking()?.is_ok());
        drop(handle);
        assert_eq!(store.load(&session.root)?.unwrap().panels, session.panels);
        assert_eq!(store.load(&root)?.unwrap().schema, 1);
        assert!(store.last_project()?.is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(store.path(&root))?.permissions().mode() & 0o777,
                0o600
            );
        }
        fs::write(store.path(&root), b"{broken")?;
        assert!(store.load(&root).is_err());
        assert_eq!(fs::read(store.path(&root))?, b"{broken");
        Ok(())
    }
    #[test]
    fn session_rejects_traversal_and_duplicate_tabs() {
        let mut session = Session {
            schema: 1,
            root: "/project".into(),
            documents: vec![SavedDocument {
                path: "../escape".into(),
                group: 0,
                cursor: (0, 0),
                draft: None,
                baseline: None,
            }],
            active: [None, None],
            active_group: 0,
            split: false,
            split_sizes: None,
            panels: None,
        };
        assert!(session.validate().is_err());
        session.documents[0].path = "a.php".into();
        assert!(session.validate().is_ok());
        session.documents.push(session.documents[0].clone());
        assert!(session.validate().is_err());
    }
}
