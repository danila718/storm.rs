use crate::Entry;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

/// A filesystem view, independent of the ignore-aware search index.
/// Only expanded directories are read, so build/dependency trees stay cheap.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FileTree {
    pub entries: Vec<Entry>,
    pub warnings: usize,
    pub truncated: bool,
}

impl FileTree {
    pub fn scan(root: &Path, expanded: &BTreeSet<PathBuf>) -> Self {
        Self::scan_with_limit(root, expanded, 100_000)
    }

    fn scan_with_limit(root: &Path, expanded: &BTreeSet<PathBuf>, limit: usize) -> Self {
        let mut result = Self::default();
        let mut pending = vec![PathBuf::new()];
        while let Some(relative) = pending.pop() {
            let directory = root.join(&relative);
            // Do not follow symlinks, including directories replaced since enumeration.
            if !directory.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                result.warnings += 1;
                continue;
            }
            let entries = match std::fs::read_dir(&directory) {
                Ok(entries) => entries,
                Err(_) => {
                    result.warnings += 1;
                    continue;
                }
            };
            for entry in entries {
                let entry = match entry.and_then(|e| e.file_type().map(|kind| (e, kind))) {
                    Ok((entry, kind)) if !kind.is_symlink() && entry.file_name() != ".git" => {
                        (entry, kind)
                    }
                    Ok(_) => continue,
                    Err(_) => {
                        result.warnings += 1;
                        continue;
                    }
                };
                if result.entries.len() == limit {
                    result.truncated = true;
                    break;
                }
                let path = relative.join(entry.0.file_name());
                let directory = entry.1.is_dir();
                if directory && expanded.contains(&path) {
                    pending.push(path.clone());
                }
                result.entries.push(Entry { path, directory });
            }
            if result.truncated {
                break;
            }
        }
        result.entries.sort_by(|a, b| a.path.cmp(&b.path));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn ignored_files_are_visible_but_collapsed_directories_are_not_scanned() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        std::fs::write(root.join(".gitignore"), ".env\nignored/\n")?;
        std::fs::write(root.join(".ignore"), "local.txt\n")?;
        for name in [".env", "local.txt"] {
            std::fs::write(root.join(name), "needle")?;
        }
        for name in [
            ".git",
            "ignored",
            "target",
            "vendor",
            "node_modules",
            ".local",
        ] {
            std::fs::create_dir_all(root.join(name).join("nested"))?;
            std::fs::write(root.join(name).join("nested/file.txt"), "needle")?;
        }
        let collapsed = FileTree::scan(&root, &BTreeSet::new());
        assert_eq!(collapsed.entries.len(), 9);
        assert!(
            collapsed
                .entries
                .iter()
                .all(|e| e.path.components().count() == 1)
        );
        assert!(!collapsed.entries.iter().any(|e| e.path.starts_with(".git")));
        for name in [
            ".env",
            "local.txt",
            "ignored",
            "target",
            "vendor",
            "node_modules",
            ".local",
        ] {
            assert!(collapsed.entries.iter().any(|e| e.path == Path::new(name)));
        }
        let expanded = BTreeSet::from([
            PathBuf::from("ignored"),
            "ignored/nested".into(),
            "target/nested".into(),
        ]);
        let tree = FileTree::scan(&root, &expanded);
        assert!(
            tree.entries
                .iter()
                .any(|e| e.path == Path::new("ignored/nested/file.txt"))
        );
        // An expanded descendant of a collapsed parent must remain unread.
        assert!(
            !tree
                .entries
                .iter()
                .any(|e| e.path == Path::new("target/nested"))
        );
        assert_eq!(
            crate::load_file(&root, &root.join("ignored/nested/file.txt"))?
                .text
                .as_ref(),
            "needle"
        );
        let index = crate::FileIndex::scan(&root);
        assert!(!index.entries.iter().any(|e| e.path == Path::new(".env")
            || e.path.starts_with("ignored")
            || e.path.starts_with("target")));
        assert_eq!(collapsed, FileTree::scan(&root, &BTreeSet::new()));
        Ok(())
    }

    #[test]
    fn refresh_detects_ignored_creation_rename_deletion_and_bounds_rows() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        std::fs::write(root.join(".gitignore"), "*\n")?;
        std::fs::write(root.join("one.txt"), "one")?;
        let before = FileTree::scan(&root, &BTreeSet::new());
        std::fs::rename(root.join("one.txt"), root.join("two.txt"))?;
        let after = FileTree::scan(&root, &BTreeSet::new());
        assert_ne!(before, after);
        assert!(after.entries.iter().any(|e| e.path == Path::new("two.txt")));
        std::fs::remove_file(root.join("two.txt"))?;
        assert_eq!(FileTree::scan(&root, &BTreeSet::new()).entries.len(), 1);
        std::fs::write(root.join("three.txt"), "three")?;
        let limited = FileTree::scan_with_limit(&root, &BTreeSet::new(), 1);
        assert_eq!(limited.entries.len(), 1);
        assert!(limited.truncated);
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir()?;
            std::fs::write(outside.path().join("secret.txt"), "outside")?;
            std::os::unix::fs::symlink(outside.path(), root.join("link"))?;
            let tree = FileTree::scan(&root, &BTreeSet::from(["link".into(), "../".into()]));
            assert!(
                !tree
                    .entries
                    .iter()
                    .any(|e| e.path.starts_with("link") || e.path.starts_with(".."))
            );
        }
        Ok(())
    }
}
