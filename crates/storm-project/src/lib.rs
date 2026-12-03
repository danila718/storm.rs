//! Local project discovery. Call filesystem operations on a background executor.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use storm_core::ProjectContext;

#[derive(Clone)]
pub struct LoadedFile {
    pub path: std::path::PathBuf,
    pub text: std::sync::Arc<str>,
}

pub fn load_file(root: &Path, path: &Path) -> Result<LoadedFile> {
    let path = path.canonicalize()?;
    ensure!(path.starts_with(root), "File is outside the open project");
    ensure!(
        path.metadata()?.len() <= 5 * 1024 * 1024,
        "Prototype supports text files up to 5 MiB"
    );
    let text = std::fs::read_to_string(&path).context("Cannot read UTF-8 text file")?;
    ensure!(!text.contains('\0'), "Binary files cannot be edited");
    Ok(LoadedFile {
        path,
        text: text.into(),
    })
}

pub fn save_file(path: &Path, previous: &str, text: &str) -> Result<()> {
    use std::io::Write;
    let disk = std::fs::read_to_string(path).context("Cannot read the file before saving")?;
    ensure!(
        disk == previous,
        "File changed on disk; save cancelled to preserve external changes"
    );
    let permissions = path.metadata()?.permissions();
    let mut temporary =
        tempfile::NamedTempFile::new_in(path.parent().context("Missing parent directory")?)?;
    temporary.as_file().set_permissions(permissions)?;
    temporary.write_all(text.as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn save_preserves_line_endings_and_refuses_external_changes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("file.php");
        std::fs::write(&path, "<?php\r\n// 😀\r\n")?;
        let loaded = load_file(dir.path().canonicalize()?.as_path(), &path)?;
        save_file(&path, &loaded.text, "<?php\r\n// changed 😀\r\n")?;
        assert_eq!(
            std::fs::read_to_string(&path)?,
            "<?php\r\n// changed 😀\r\n"
        );
        assert!(save_file(&path, &loaded.text, "lost").is_err());
        assert!(std::fs::read_to_string(path)?.contains("changed"));
        Ok(())
    }
}
