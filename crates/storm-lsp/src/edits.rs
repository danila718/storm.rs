use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug)]
pub struct EditFile {
    pub path: PathBuf,
    pub before: Arc<str>,
    pub after: Arc<str>,
    pub version: Option<u64>,
}
#[derive(Clone, Debug, Default)]
pub struct EditPlan {
    pub files: Vec<EditFile>,
}

/// Strict UTF-16 conversion: reject surrogate halves and positions beyond a line.
pub fn byte_offset(text: &str, line: u32, character: u32) -> Result<usize> {
    let mut start = 0;
    for _ in 0..line {
        start += text[start..].find('\n').context("Line outside document")? + 1;
    }
    let content = text[start..]
        .split('\n')
        .next()
        .unwrap_or_default()
        .trim_end_matches('\r');
    let mut units = 0;
    for (offset, ch) in content.char_indices() {
        if units == character {
            return Ok(start + offset);
        }
        units += ch.len_utf16() as u32;
        ensure!(
            units <= character,
            "Position splits a UTF-16 surrogate pair"
        );
    }
    ensure!(units == character, "Column outside document");
    Ok(start + content.len())
}
fn position(text: &str, value: &Value) -> Result<usize> {
    byte_offset(
        text,
        value["line"].as_u64().context("Missing line")?.try_into()?,
        value["character"]
            .as_u64()
            .context("Missing character")?
            .try_into()?,
    )
}
/// Prepare all files before touching a buffer. Resource operations are deliberately unsupported.
pub fn prepare_edit(
    root: &Path,
    edit: &Value,
    mut load: impl FnMut(&Path) -> Result<(Arc<str>, Option<u64>)>,
) -> Result<EditPlan> {
    let root = root.canonicalize()?;
    let mut grouped: BTreeMap<String, (Option<u64>, Vec<Value>)> = BTreeMap::new();
    if let Some(changes) = edit["changes"].as_object() {
        for (uri, edits) in changes {
            grouped.insert(
                uri.clone(),
                (None, edits.as_array().context("Invalid edits")?.clone()),
            );
        }
    }
    if let Some(changes) = edit["documentChanges"].as_array() {
        ensure!(grouped.is_empty(), "Ambiguous workspace edit");
        for change in changes {
            ensure!(
                change.get("kind").is_none(),
                "File create/rename/delete operations are not supported"
            );
            let uri = change["textDocument"]["uri"]
                .as_str()
                .context("Missing document URI")?;
            ensure!(
                !grouped.contains_key(uri),
                "Repeated document edits are not supported"
            );
            let raw = &change["textDocument"]["version"];
            ensure!(
                raw.is_null() || raw.as_u64().is_some(),
                "Invalid document version"
            );
            grouped.insert(
                uri.into(),
                (
                    raw.as_u64(),
                    change["edits"].as_array().context("Missing edits")?.clone(),
                ),
            );
        }
    }
    let mut plan = EditPlan::default();
    ensure!(grouped.len() <= 256, "Too many files in one edit");
    for (uri, (requested, edits)) in grouped {
        let path = url::Url::parse(&uri)?
            .to_file_path()
            .map_err(|_| anyhow::anyhow!("Only file URIs are supported"))?
            .canonicalize()?;
        ensure!(path.starts_with(&root), "Edit escapes the project");
        ensure!(
            !plan.files.iter().any(|f| f.path == path),
            "Duplicate canonical file path"
        );
        let (before, version) = load(&path)?;
        ensure!(
            requested.is_none() || requested == version,
            "Workspace edit targets an obsolete document version"
        );
        let mut ranges = Vec::new();
        for edit in edits {
            ensure!(
                edit.get("annotationId").is_none(),
                "Annotated edits require confirmation support"
            );
            let start = position(&before, &edit["range"]["start"])?;
            let end = position(&before, &edit["range"]["end"])?;
            ensure!(start <= end, "Inverted edit range");
            ranges.push((
                start,
                end,
                edit["newText"]
                    .as_str()
                    .context("Missing newText")?
                    .to_string(),
            ));
        }
        // Stable ordering preserves the LSP order of insertions at the same position.
        ranges.sort_by_key(|(start, end, _)| (*start, *end));
        for pair in ranges.windows(2) {
            ensure!(pair[0].1 <= pair[1].0, "Overlapping edits");
        }
        let mut after = before.to_string();
        for (start, end, new_text) in ranges.into_iter().rev() {
            after.replace_range(start..end, &new_text);
        }
        if after.as_str() != before.as_ref() {
            plan.files.push(EditFile {
                path,
                before,
                after: after.into(),
                version,
            });
        }
    }
    ensure!(
        !plan.files.is_empty(),
        "No text changes returned by the server"
    );
    Ok(plan)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn ordered_insertions_and_multifile_preflight() -> Result<()> {
        let root = tempfile::tempdir()?;
        let first = root.path().join("first.php");
        let second = root.path().join("second.php");
        std::fs::write(&first, "body")?;
        std::fs::write(&second, "second")?;
        let position = json!({"line":0,"character":0});
        let mut edit = json!({"changes":{crate::file_uri(&first)?:[
            {"range":{"start":position,"end":position},"newText":"one "},
            {"range":{"start":position,"end":position},"newText":"two "}
        ]}});
        let plan = prepare_edit(root.path(), &edit, |path| {
            Ok((std::fs::read_to_string(path)?.into(), None))
        })?;
        assert_eq!(&*plan.files[0].after, "one two body");
        edit["changes"][crate::file_uri(&second)?] = json!([{"range":{"start":{"line":99,"character":0},"end":{"line":99,"character":0}},"newText":"bad"}]);
        assert!(
            prepare_edit(root.path(), &edit, |path| Ok((
                std::fs::read_to_string(path)?.into(),
                None
            )))
            .is_err()
        );
        assert_eq!(std::fs::read_to_string(first)?, "body");
        Ok(())
    }
    #[test]
    fn unicode_positions_and_conflicting_edits_are_rejected() -> Result<()> {
        assert_eq!(byte_offset("😀x\r\ny", 0, 2)?, 4);
        assert!(byte_offset("😀", 0, 1).is_err());
        assert!(byte_offset("a\n", 0, 2).is_err());
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("a.php");
        std::fs::write(&path, "😀foo")?;
        let uri = crate::file_uri(&path)?;
        let edit = json!({"documentChanges":[{"textDocument":{"uri":uri,"version":2},"edits":[{"range":{"start":{"line":0,"character":2},"end":{"line":0,"character":5}},"newText":"bar"}]}]});
        let plan = prepare_edit(dir.path(), &edit, |_| Ok(("😀foo".into(), Some(2))))?;
        assert_eq!(&*plan.files[0].after, "😀bar");
        assert!(prepare_edit(dir.path(), &edit, |_| Ok(("😀foo".into(), Some(3)))).is_err());
        let mut overlap = edit.clone();
        let duplicate = overlap["documentChanges"][0]["edits"][0].clone();
        overlap["documentChanges"][0]["edits"]
            .as_array_mut()
            .unwrap()
            .push(duplicate);
        assert!(prepare_edit(dir.path(), &overlap, |_| Ok(("😀foo".into(), Some(2)))).is_err());
        assert!(
            prepare_edit(
                dir.path(),
                &json!({"documentChanges":[{"kind":"delete","uri":uri}]}),
                |_| unreachable!()
            )
            .is_err()
        );
        Ok(())
    }
}
