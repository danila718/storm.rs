//! UI-independent application settings and shared identities.

mod settings;

pub use settings::{BottomPanel, CommandId, Settings, ThemePreference};

use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct DocumentId(pub u64);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct DocumentVersion(pub u64);

/// A canonical local project root shared by services. Opening it does not execute code.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectContext {
    pub root: PathBuf,
}
