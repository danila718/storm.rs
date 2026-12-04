//! UI-independent application settings and shared identities.

mod settings;

pub use settings::{BottomPanel, CommandId, PanelSettings, Settings, ThemePreference};

use std::{path::PathBuf, sync::Arc};

/// Immutable text handed to saving and language services; the editor owns the mutable buffer.
#[derive(Clone, Debug)]
pub struct DocumentSnapshot {
    pub id: DocumentId,
    pub version: DocumentVersion,
    pub path: PathBuf,
    pub text: Arc<str>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct DocumentId(pub u64);

/// A live project instance. Allocated by the window, never reused after close.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ProjectId(pub u64);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct DocumentVersion(pub u64);

/// A canonical local project root shared by services. Opening it does not execute code.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectContext {
    pub root: PathBuf,
}
