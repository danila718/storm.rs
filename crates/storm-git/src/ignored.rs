use crate::{capture_with_input, path_bytes, validate_path};
use anyhow::{Result, ensure};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Duration,
};

/// Classify only the supplied paths, relative to `root`, without walking subtrees.
/// Git applies nested/global excludes and skips tracked files. Run in the background.
pub fn ignored_paths<'a>(
    root: &Path,
    paths: impl IntoIterator<Item = &'a Path>,
) -> Result<BTreeSet<PathBuf>> {
    let mut input = Vec::new();
    for path in paths {
        validate_path(path)?;
        let bytes = path.as_os_str().as_encoded_bytes();
        ensure!(!bytes.contains(&0), "Git path contains NUL");
        // A filename beginning with ':' must not become Git pathspec magic.
        input.extend_from_slice(b"./");
        input.extend_from_slice(bytes);
        input.push(0);
    }
    if input.is_empty() {
        return Ok(BTreeSet::new());
    }
    // Unlike diff/status, check-ignore rejects --literal-pathspecs. Stdin entries
    // are already individual literal paths; NUL framing preserves unusual names.
    let output = capture_with_input(
        "git".as_ref(),
        &["check-ignore".as_ref(), "-z".as_ref(), "--stdin".as_ref()],
        root,
        Some(input),
        Duration::from_secs(15),
    )?;
    ensure!(
        matches!(output.code, Some(0 | 1)),
        "Cannot read Git ignore status: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| path_bytes(path.strip_prefix(b"./").unwrap_or(path)))
        .collect()
}
