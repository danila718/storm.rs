use anyhow::Result;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub directory: bool,
}

#[derive(Clone, Default)]
pub struct FileIndex {
    pub entries: Vec<Entry>,
    pub warnings: usize,
    pub truncated: bool,
}

pub fn excluded(path: &Path) -> bool {
    path.components().any(|c| {
        matches!(
            c.as_os_str().to_str(),
            Some(".git" | "target" | ".local" | "node_modules" | "vendor")
        )
    })
}

impl FileIndex {
    pub fn scan(root: &Path) -> Self {
        let mut result = Self::default();
        let base = root.to_path_buf();
        let walker = ignore::WalkBuilder::new(root)
            .hidden(false)
            // The chosen project is the ignore boundary, even inside an ignored workspace.
            .parents(false)
            .require_git(false)
            .follow_links(false)
            .filter_entry(move |entry| {
                entry.path().strip_prefix(&base).is_ok_and(|p| !excluded(p))
                    && !entry.file_type().is_some_and(|t| t.is_symlink())
            })
            .build();
        for entry in walker {
            match entry {
                Ok(entry) if entry.depth() > 0 => {
                    if result.entries.len() >= 100_000 {
                        result.truncated = true;
                        break;
                    }
                    result.entries.push(Entry {
                        path: entry.path().strip_prefix(root).unwrap().to_path_buf(),
                        directory: entry.file_type().is_some_and(|t| t.is_dir()),
                    });
                }
                Err(_) => result.warnings += 1,
                _ => {}
            }
        }
        result.entries.sort_by(|a, b| a.path.cmp(&b.path));
        result
    }
}

#[derive(Clone, Debug)]
pub struct SearchHit {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub preview: String,
}
#[derive(Default)]
pub struct SearchResults {
    pub hits: Vec<SearchHit>,
    pub truncated: bool,
    pub skipped: usize,
}

/// Literal, case-sensitive search. Open buffers override disk contents, including new files.
pub fn search(
    root: &Path,
    index: &FileIndex,
    query: &str,
    buffers: &BTreeMap<PathBuf, Arc<str>>,
    cancelled: &AtomicBool,
) -> Result<SearchResults> {
    let mut result = SearchResults::default();
    if query.is_empty() {
        return Ok(result);
    }
    let mut paths: Vec<_> = index
        .entries
        .iter()
        .filter(|e| !e.directory)
        .map(|e| root.join(&e.path))
        .collect();
    paths.extend(buffers.keys().cloned());
    paths.sort();
    paths.dedup();
    for path in paths {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let text = if let Some(text) = buffers.get(&path) {
            text.clone()
        } else {
            match crate::load_file(root, &path) {
                Ok(file) => file.text,
                Err(_) => {
                    result.skipped += 1;
                    continue;
                }
            }
        };
        for (line, content) in text.lines().enumerate() {
            if cancelled.load(Ordering::Relaxed) {
                return Ok(result);
            }
            for (offset, _) in content.match_indices(query) {
                if result.hits.len() == 1000 {
                    result.truncated = true;
                    return Ok(result);
                }
                result.hits.push(SearchHit {
                    path: path.clone(),
                    line: line as u32,
                    column: content[..offset].encode_utf16().count() as u32,
                    preview: content.chars().take(240).collect(),
                });
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn index_respects_ignores_and_search_uses_buffers_with_utf16_positions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        std::fs::write(root.join(".gitignore"), "ignored.php\n")?;
        for (name, text) in [
            ("a.php", "old"),
            ("ignored.php", "needle"),
            ("binary", "\0needle"),
        ] {
            std::fs::write(root.join(name), text)?;
        }
        std::fs::create_dir(root.join("vendor"))?;
        std::fs::write(root.join("vendor/b.php"), "needle")?;
        let index = FileIndex::scan(&root);
        assert!(
            !index
                .entries
                .iter()
                .any(|e| e.path == Path::new("ignored.php") || e.path.starts_with("vendor"))
        );
        let buffers =
            BTreeMap::from([(root.join("a.php"), Arc::from("😀needle needle\r\nneedle"))]);
        let result = search(&root, &index, "needle", &buffers, &AtomicBool::new(false))?;
        assert_eq!(result.hits.len(), 3);
        assert_eq!(result.hits[0].column, 2);
        assert_eq!(result.hits[2].line, 1);
        assert_eq!(result.skipped, 1);
        Ok(())
    }
    #[test]
    fn project_root_isolates_parent_ignores_but_keeps_local_rules() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let parent = dir.path().canonicalize()?;
        // A checkout stored under an ignored workspace directory is still a project.
        std::fs::write(parent.join(".gitignore"), "*\n!.gitignore\n")?;
        std::fs::write(parent.join(".ignore"), "*.php\n")?;
        for name in ["checkout", "plain-folder"] {
            let root = parent.join(name);
            for path in ["app", "routes", "vendor", "storage"] {
                std::fs::create_dir_all(root.join(path))?;
            }
            if name == "checkout" {
                std::fs::create_dir(root.join(".git"))?;
            }
            for (path, text) in [
                (".gitignore", "ignored.php\n/storage/\n"),
                (".ignore", "local-only.txt\n"),
                ("app/.gitignore", "generated.php\n"),
                ("composer.json", "{}\n"),
                ("app/Controller.php", "<?php\n"),
                ("routes/web.php", "<?php\n"),
                ("ignored.php", "ignored\n"),
                ("app/generated.php", "ignored\n"),
                ("local-only.txt", "ignored\n"),
                ("vendor/autoload.php", "excluded\n"),
                ("storage/cache", "ignored\n"),
            ] {
                std::fs::write(root.join(path), text)?;
            }
            let index = FileIndex::scan(&root);
            let paths: std::collections::BTreeSet<_> =
                index.entries.iter().map(|e| e.path.as_path()).collect();
            for path in [
                ".gitignore",
                "app",
                "app/Controller.php",
                "routes",
                "routes/web.php",
                "composer.json",
            ] {
                assert!(
                    paths.contains(Path::new(path)),
                    "{name}: missing {path}; indexed {paths:?}"
                );
            }
            for path in [
                ".git",
                "ignored.php",
                "app/generated.php",
                "local-only.txt",
                "vendor",
                "storage",
            ] {
                assert!(
                    !paths.contains(Path::new(path)),
                    "{name}: unexpected {path}"
                );
            }
            assert_eq!(index.warnings, 0);
            assert!(!index.truncated);
        }
        Ok(())
    }

    #[test]
    fn file_operations_never_clobber_or_escape_project() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let file = crate::create_file(&root, Path::new("hello.php"), "original")?;
        assert!(crate::create_file(&root, Path::new("hello.php"), "lost").is_err());
        assert!(crate::create_file(&root, Path::new("../escape"), "lost").is_err());
        crate::create_file(&root, Path::new("exists.php"), "existing")?;
        assert!(crate::rename_file(&root, &file.path, Path::new("exists.php")).is_err());
        let renamed = crate::rename_file(&root, &file.path, Path::new("renamed.php"))?;
        assert_eq!(std::fs::read_to_string(renamed)?, "original");
        assert!(!file.path.exists());
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir()?;
            std::os::unix::fs::symlink(outside.path(), root.join("link"))?;
            assert!(crate::create_file(&root, Path::new("link/escape"), "lost").is_err());
        }
        Ok(())
    }
}
