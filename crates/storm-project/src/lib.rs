//! Open a local project without executing project code.
use anyhow::{Context, Result, ensure};
use std::path::Path;
use storm_core::ProjectContext;

pub fn open_project(path: &Path) -> Result<ProjectContext> {
    let root = path
        .canonicalize()
        .with_context(|| format!("Cannot open {}", path.display()))?;
    ensure!(
        root.is_dir(),
        "Project must be a directory: {}",
        root.display()
    );
    Ok(ProjectContext { root })
}
