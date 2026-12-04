//! Local project discovery. Call filesystem operations on a background executor.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use storm_core::ProjectContext;

mod index;
mod session;
mod tree;
mod watch;
mod workspace_session;
pub use index::*;
pub use session::*;
pub use tree::*;
pub use watch::*;
pub use workspace_session::*;

pub const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Clone)]
pub struct LoadedFile {
    pub path: std::path::PathBuf,
    pub text: std::sync::Arc<str>,
}

pub fn load_file(root: &Path, path: &Path) -> Result<LoadedFile> {
    use std::io::Read;
    let path = path.canonicalize()?;
    ensure!(path.starts_with(root), "File is outside the open project");
    ensure!(
        path.metadata()?.is_file(),
        "Only regular files can be edited"
    );
    let file = std::fs::File::open(&path).context("Cannot open text file")?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "Only regular files can be edited");
    ensure!(
        metadata.len() <= MAX_FILE_BYTES,
        "Editor supports text files up to 5 MiB"
    );
    let mut text = String::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_string(&mut text)
        .context("Cannot read UTF-8 text file")?;
    ensure!(
        text.len() as u64 <= MAX_FILE_BYTES,
        "File grew beyond 5 MiB while reading"
    );
    ensure!(!text.contains('\0'), "Binary files cannot be edited");
    Ok(LoadedFile {
        path,
        text: text.into(),
    })
}

/// A new file must have an existing parent inside the project. Never overwrite.
pub fn create_file(root: &Path, relative: &Path, text: &str) -> Result<LoadedFile> {
    use std::io::Write;
    let path = destination(root, relative)?;
    let mut temporary = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    temporary.write_all(text.as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary.persist_noclobber(&path)?;
    load_file(root, &path)
}

pub fn destination(root: &Path, relative: &Path) -> Result<std::path::PathBuf> {
    ensure!(
        !relative.as_os_str().is_empty()
            && relative
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
        "Use a relative path without .. or . components"
    );
    let path = root.join(relative);
    let parent = path.parent().context("Missing parent")?.canonicalize()?;
    ensure!(parent.starts_with(root), "Parent is outside the project");
    Ok(parent.join(path.file_name().context("Missing filename")?))
}

/// Hard-link then unlink gives a no-clobber rename on the project's filesystem.
pub fn rename_file(root: &Path, source: &Path, relative: &Path) -> Result<std::path::PathBuf> {
    let source = load_file(root, source)?.path;
    let target = destination(root, relative)?;
    if source == target {
        return Ok(source);
    }
    std::fs::hard_link(&source, &target)
        .context("Cannot rename (destination may already exist)")?;
    if let Err(error) = std::fs::remove_file(&source) {
        let _ = std::fs::remove_file(&target);
        return Err(error.into());
    }
    Ok(target)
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
