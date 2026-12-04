use gpui_kit::assets::IconName;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use storm_project::Entry;

#[cfg(test)]
mod integration_tests;

impl super::ProjectWorkspace {
    pub(super) fn refresh_tree(&mut self, cx: &mut gpui_kit::Context<Self>) {
        use gpui_kit::{AppContext, Context, ScrollStrategy};
        let Some(project) = &self.project else { return };
        let root = project.root.clone();
        let expanded = self.expanded.clone();
        let generation = self.generation;
        self.tree_task = Some(cx.spawn(async move |owner, cx| {
            let (tree, ignored) = cx
                .background_spawn(async move {
                    let tree = storm_project::FileTree::scan(&root, &expanded);
                    // A plain folder or unavailable Git still has a usable file tree.
                    let ignored = storm_git::ignored_paths(
                        &root,
                        tree.entries.iter().map(|entry| entry.path.as_path()),
                    )
                    .unwrap_or_default();
                    (tree, ignored)
                })
                .await;
            let _ = owner.update(cx, |this, cx: &mut Context<Self>| {
                if this.generation != generation || this.closing {
                    return;
                }
                if *this.tree != tree || *this.tree_ignored != ignored {
                    this.tree = std::sync::Arc::new(tree);
                    this.tree_ignored = std::sync::Arc::new(ignored);
                    cx.notify();
                }
                if let Some(path) = &this.tree_reveal
                    && let Some(index) = visible_entries(&this.tree.entries, &this.expanded)
                        .iter()
                        .position(|entry| &entry.path == path)
                {
                    this.tree_reveal = None;
                    this.tree_scroll.scroll_to_item(index, ScrollStrategy::Top);
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn toggle_directory(&mut self, path: PathBuf, cx: &mut gpui_kit::Context<Self>) {
        if !self.expanded.remove(&path) {
            self.expanded.insert(path);
        }
        self.tree_reveal = None;
        self.refresh_tree(cx);
        cx.notify();
    }
}

/// Sort siblings, then walk in preorder so a directory's children stay beneath it.
/// Hidden subtrees are filtered before allocating or sorting rows.
pub(super) fn visible_entries(entries: &[Entry], expanded: &BTreeSet<PathBuf>) -> Vec<Entry> {
    let mut children: BTreeMap<&Path, Vec<&Entry>> = BTreeMap::new();
    for entry in entries {
        if entry
            .path
            .ancestors()
            .skip(1)
            .filter(|p| !p.as_os_str().is_empty())
            .all(|p| expanded.contains(p))
        {
            children
                .entry(entry.path.parent().unwrap_or(Path::new("")))
                .or_default()
                .push(entry);
        }
    }
    for siblings in children.values_mut() {
        siblings.sort_by_cached_key(|entry| {
            (
                !entry.directory,
                entry
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase(),
                entry.path.clone(),
            )
        });
    }
    let mut stack: Vec<_> = children
        .get(Path::new(""))
        .into_iter()
        .flatten()
        .rev()
        .copied()
        .collect();
    let mut visible = Vec::new();
    while let Some(entry) = stack.pop() {
        visible.push(entry.clone());
        if entry.directory
            && let Some(nested) = children.get(entry.path.as_path())
        {
            stack.extend(nested.iter().rev().copied());
        }
    }
    visible
}

pub(crate) fn file_icon(path: &Path, dark: bool) -> (IconName, u32) {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let extension = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let purple = if dark { 0xa6a0ed } else { 0x6658ad };
    let blue = if dark { 0x7db6ea } else { 0x326ca8 };
    let green = if dark { 0x8ac99b } else { 0x347a48 };
    let amber = if dark { 0xdec078 } else { 0x936b16 };
    let orange = if dark { 0xe9a17c } else { 0xab582e };
    let red = if dark { 0xed928e } else { 0xb44c48 };
    let muted = if dark { 0x9ca9bb } else { 0x667386 };
    if name.ends_with(".blade.php") {
        return (IconName::CodeXml, red);
    }
    if name.starts_with(".git") {
        return (IconName::GitBranch, orange);
    }
    if name == "dockerfile"
        || name.starts_with("dockerfile.")
        || name.ends_with(".dockerfile")
        || name == "containerfile"
        || name.starts_with("containerfile.")
        || name.ends_with(".containerfile")
        || name.starts_with("docker-compose.")
        || name.starts_with("compose.")
    {
        return (IconName::Container, blue);
    }
    if name.ends_with(".lock") || name.ends_with("-lock.json") || name.ends_with("-lock.yaml") {
        return (IconName::LockKeyhole, muted);
    }
    if matches!(
        name.as_str(),
        "composer.json" | "package.json" | "cargo.toml" | "pyproject.toml" | "go.mod"
    ) {
        return (IconName::Package, amber);
    }
    if name == ".env"
        || name.starts_with(".env.")
        || name.ends_with(".env")
        || matches!(
            name.as_str(),
            ".editorconfig" | ".npmrc" | ".prettierrc" | ".eslintrc"
        )
    {
        return (IconName::Settings2, muted);
    }
    match extension.as_str() {
        "php" => (IconName::FileCode, purple),
        "rs" => (IconName::Cog, orange),
        "js" | "jsx" | "mjs" | "cjs" => (IconName::Braces, amber),
        "ts" | "tsx" => (IconName::Braces, blue),
        "html" | "htm" | "xml" | "vue" | "svelte" => (IconName::CodeXml, red),
        "css" | "scss" | "sass" | "less" => (IconName::FileCode, blue),
        "py" | "rb" | "sh" | "bash" | "zsh" => (IconName::SquareTerminal, green),
        "go" | "c" | "h" | "cpp" | "hpp" | "java" | "kt" | "swift" | "cs" => {
            (IconName::FileCode, blue)
        }
        "json" | "jsonc" => (IconName::Braces, amber),
        "toml" | "yaml" | "yml" | "ini" | "conf" => (IconName::Settings2, muted),
        "sql" | "sqlite" | "db" => (IconName::Database, blue),
        "svg" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" => (IconName::Image, green),
        "zip" | "gz" | "tar" | "7z" | "rar" => (IconName::FileArchive, amber),
        "md" | "mdx" | "txt" | "rst" => (IconName::FileText, blue),
        _ => (IconName::File, muted),
    }
}

#[cfg(test)]
mod tests {
    use super::visible_entries;
    use std::{collections::BTreeSet, path::PathBuf};
    use storm_project::{Entry, FileIndex};

    #[test]
    fn directories_precede_sibling_files_without_detaching_their_children() {
        let index = FileIndex {
            entries: [
                (".env", false),
                ("README.md", false),
                ("app", true),
                ("app/A.php", false),
                ("app/Http", true),
                ("app/Http/Controllers", true),
                ("app/Http/Controllers/Controller.php", false),
                ("routes", true),
                ("routes/web.php", false),
                ("app/z.php", false),
            ]
            .into_iter()
            .map(|(path, directory)| Entry {
                path: path.into(),
                directory,
            })
            .collect(),
            ..FileIndex::default()
        };
        let expanded = BTreeSet::from([PathBuf::from("app"), PathBuf::from("app/Http")]);
        let paths: Vec<_> = visible_entries(&index.entries, &expanded)
            .into_iter()
            .map(|e| e.path)
            .collect();
        assert_eq!(
            paths,
            [
                "app",
                "app/Http",
                "app/Http/Controllers",
                "app/A.php",
                "app/z.php",
                "routes",
                ".env",
                "README.md"
            ]
            .map(PathBuf::from)
        );
        let collapsed: Vec<_> = visible_entries(&index.entries, &BTreeSet::new())
            .into_iter()
            .map(|e| e.path)
            .collect();
        assert_eq!(
            collapsed,
            ["app", "routes", ".env", "README.md"].map(PathBuf::from)
        );
    }
}
