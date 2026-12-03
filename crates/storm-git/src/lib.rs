//! Read-only system Git integration, with machine-readable paths and bounded output.
use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};
use storm_platform::process::capture;

#[derive(Clone, Debug)]
pub struct Change {
    pub path: PathBuf,
    pub index: char,
    pub worktree: char,
}
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub root: PathBuf,
    pub changes: Vec<Change>,
}

fn git(root: &Path, args: &[&OsStr]) -> Result<Vec<u8>> {
    let output = capture(OsStr::new("git"), args, root)?;
    ensure!(
        output.code == Some(0),
        "Git: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}
pub fn status(root: &Path) -> Result<Status> {
    let top = git(root, &["rev-parse".as_ref(), "--show-toplevel".as_ref()])?;
    let top = String::from_utf8(top)?.trim_end_matches('\n').to_owned();
    let root = PathBuf::from(top);
    let bytes = git(
        &root,
        &[
            "status".as_ref(),
            "--porcelain=v1".as_ref(),
            "-z".as_ref(),
            "--untracked-files=all".as_ref(),
        ],
    )?;
    Ok(Status {
        root,
        changes: parse_status(&bytes)?,
    })
}
fn parse_status(bytes: &[u8]) -> Result<Vec<Change>> {
    let mut fields = bytes
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty());
    let mut changes = Vec::new();
    while let Some(field) = fields.next() {
        ensure!(
            field.len() >= 4 && field[2] == b' ',
            "Invalid Git status record"
        );
        let index = field[0] as char;
        let worktree = field[1] as char;
        #[cfg(unix)]
        let path = {
            use std::os::unix::ffi::OsStrExt;
            PathBuf::from(OsStr::from_bytes(&field[3..]))
        };
        #[cfg(not(unix))]
        let path = PathBuf::from(std::str::from_utf8(&field[3..])?);
        changes.push(Change {
            path,
            index,
            worktree,
        });
        if index == 'R' || index == 'C' || worktree == 'R' || worktree == 'C' {
            fields.next().context("Missing rename source")?;
        }
    }
    Ok(changes)
}
pub fn diff(root: &Path, change: &Change) -> Result<String> {
    let mut args: Vec<&OsStr> = vec![
        "diff".as_ref(),
        "--no-ext-diff".as_ref(),
        "--no-textconv".as_ref(),
        "--color=never".as_ref(),
    ];
    if change.index == '?' {
        args.extend([
            "--no-index".as_ref(),
            "--".as_ref(),
            "/dev/null".as_ref(),
            change.path.as_os_str(),
        ]);
        let output = capture("git".as_ref(), &args, root)?;
        ensure!(
            matches!(output.code, Some(0 | 1)),
            "Git: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    if change.worktree == ' ' {
        args.push("--cached".as_ref());
    }
    args.extend(["--".as_ref(), change.path.as_os_str()]);
    Ok(String::from_utf8_lossy(&git(root, &args)?).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    #[test]
    fn status_and_diff_handle_spaces_unicode_and_renames() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let run = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(root)
                .output()
                .unwrap();
            assert!(output.status.success(), "{:?}", output);
        };
        run(&["init", "-q"]);
        run(&["config", "user.name", "Test"]);
        run(&["config", "user.email", "test@example.invalid"]);
        std::fs::write(root.join("a name.php"), "<?php\n// before\n")?;
        run(&["add", "."]);
        run(&["commit", "-qm", "fixture"]);
        run(&["mv", "a name.php", "новый.php"]);
        let report = status(root)?;
        assert_eq!(report.changes.len(), 1);
        assert_eq!(report.changes[0].path, PathBuf::from("новый.php"));
        assert_eq!(report.changes[0].index, 'R');
        std::fs::write(root.join("новый.php"), "<?php\n// after\n")?;
        let report = status(root)?;
        assert!(diff(root, &report.changes[0])?.contains("+// after"));
        std::fs::write(root.join("-new.php"), "untracked\n")?;
        let report = status(root)?;
        let new = report.changes.iter().find(|c| c.index == '?').unwrap();
        assert!(diff(root, new)?.contains("+untracked"));
        Ok(())
    }
}
