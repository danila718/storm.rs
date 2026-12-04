use super::*;
use std::{fs, process::Command};
struct Repo {
    dir: tempfile::TempDir,
    repo: Repository,
}
impl Repo {
    fn branch(&self, name: &str) -> Branch {
        self.repo
            .status()
            .unwrap()
            .refs
            .into_iter()
            .find(|b| b.name == name)
            .unwrap()
    }
    fn new() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        command(dir.path(), &["init", "-q", "-b", "master"]);
        command(dir.path(), &["config", "user.name", "Storm Test"]);
        command(
            dir.path(),
            &["config", "user.email", "test@example.invalid"],
        );
        let repo = Repository::discover(dir.path())?;
        Ok(Self { dir, repo })
    }
    fn path(&self) -> &Path {
        self.dir.path()
    }
    fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        fs::write(self.path().join(path), text).unwrap();
    }
    fn git(&self, args: &[&str]) -> String {
        command(self.path(), args)
    }
    fn exec(&self, op: Operation) -> Result<String> {
        self.repo.execute(&op, &self.repo.status()?.stamp)
    }
    fn change(&self, path: &str) -> Change {
        self.repo
            .status()
            .unwrap()
            .changes
            .into_iter()
            .find(|c| c.path == Path::new(path))
            .unwrap()
    }
    fn seed(&self) {
        self.write(
            "code.php",
            (0..35).map(|i| format!("line {i}\n")).collect::<String>(),
        );
        self.git(&["add", "."]);
        self.git(&["commit", "-qm", "initial"]);
    }
}

#[test]
fn ignored_paths_follow_git_rules_without_marking_tracked_files() -> Result<()> {
    let r = Repo::new()?;
    fs::create_dir(r.path().join("vendor"))?;
    fs::create_dir(r.path().join("src"))?;
    r.write(".gitignore", ".env\nvendor/\n*.log\n!keep.log\n");
    r.write("src/.gitignore", "*.cache\n!keep.cache\n");
    r.write(".git/info/exclude", "private.txt\n");
    let global = tempfile::NamedTempFile::new()?;
    fs::write(global.path(), "*.global\n")?;
    r.git(&[
        "config",
        "core.excludesFile",
        global.path().to_str().unwrap(),
    ]);
    let paths = [
        ".env",
        "vendor",
        "vendor/library.php",
        "src",
        "src/temp.cache",
        "src/keep.cache",
        "private.txt",
        "settings.global",
        "a b\nc.log",
        ":(glob)secret.log",
        "keep.log",
        "tracked.log",
        "normal.php",
    ];
    r.write(".env", "");
    r.write("tracked.log", "");
    r.git(&["add", "-f", "tracked.log"]);
    assert_eq!(
        ignored_paths(r.path(), paths.iter().map(Path::new))?,
        [
            ".env",
            "vendor",
            "vendor/library.php",
            "src/temp.cache",
            "private.txt",
            "settings.global",
            "a b\nc.log",
            ":(glob)secret.log"
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect()
    );
    // Paths stay relative to the project when it is a subdirectory of the repo.
    assert_eq!(
        ignored_paths(
            &r.path().join("src"),
            [Path::new("temp.cache"), Path::new("keep.cache")]
        )?,
        [PathBuf::from("temp.cache")].into()
    );
    assert!(ignored_paths(r.path(), [Path::new("normal.php")])?.is_empty());
    assert!(ignored_paths(r.path(), std::iter::empty())?.is_empty());
    // Re-evaluate the index and excludes, even if directory entries did not change.
    r.git(&["add", "-f", ".env"]);
    assert!(ignored_paths(r.path(), [Path::new(".env")])?.is_empty());
    r.write(".gitignore", "");
    assert!(ignored_paths(r.path(), [Path::new("vendor")])?.is_empty());
    Ok(())
}

#[cfg(unix)]
#[test]
fn ignored_paths_preserve_non_utf8_names() -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let r = Repo::new()?;
    r.write(".gitignore", "*.log\n");
    let path = PathBuf::from(OsStr::from_bytes(b"non-utf8-\xff.log"));
    // check-ignore also accepts absent paths (macOS cannot create non-UTF-8 names).
    assert_eq!(ignored_paths(r.path(), [path.as_path()])?, [path].into());
    Ok(())
}

#[test]
fn default_branch_uses_remote_head_before_local_fallbacks() -> Result<()> {
    let r = Repo::new()?;
    assert!(r.repo.status()?.default_branch.is_none());
    assert!(r.repo.log(Some("HEAD"), 200)?.is_empty());
    r.seed();
    r.git(&["config", "init.defaultBranch", "missing"]);
    assert_eq!(
        r.repo.status()?.default_branch.as_deref(),
        Some("refs/heads/master")
    );
    r.git(&["branch", "main"]);
    assert_eq!(
        r.repo.status()?.default_branch.as_deref(),
        Some("refs/heads/main")
    );
    r.git(&["branch", "trunk"]);
    r.git(&["config", "init.defaultBranch", "trunk"]);
    assert_eq!(
        r.repo.status()?.default_branch.as_deref(),
        Some("refs/heads/trunk")
    );
    // Recorded remote HEAD wins even for a nonstandard default branch. No network.
    r.git(&[
        "remote",
        "add",
        "origin",
        "https://fixture.invalid/repo.git",
    ]);
    r.git(&["update-ref", "refs/remotes/origin/stable", "HEAD"]);
    r.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/stable",
    ]);
    assert_eq!(
        r.repo.status()?.default_branch.as_deref(),
        Some("refs/remotes/origin/stable")
    );
    r.git(&["branch", "stable"]);
    assert_eq!(
        r.repo.status()?.default_branch.as_deref(),
        Some("refs/heads/stable")
    );
    // Polling an unchanged repository yields identical snapshots.
    assert_eq!(r.repo.status()?, r.repo.status()?);
    Ok(())
}

#[test]
fn head_history_follows_checkout_and_detached_head() -> Result<()> {
    let r = Repo::new()?;
    r.seed();
    r.git(&["checkout", "-qb", "feature"]);
    r.write("feature.txt", "feature\n");
    r.git(&["add", "."]);
    r.git(&["commit", "-qm", "feature only"]);
    let feature = r.git(&["rev-parse", "HEAD"]).trim().to_owned();
    assert_eq!(r.repo.log(Some("HEAD"), 200)?[0].subject, "feature only");
    r.git(&["checkout", "master"]);
    assert_eq!(r.repo.log(Some("HEAD"), 200)?.len(), 1);
    assert_eq!(r.repo.log(Some("refs/heads/feature"), 200)?.len(), 2);
    r.git(&["checkout", "--detach", &feature]);
    assert_eq!(r.repo.log(Some("HEAD"), 200)?[0].id, feature);
    assert!(!r.repo.status()?.refs.iter().any(|b| b.current));
    Ok(())
}

#[test]
fn log_filters_commit_files_and_branch_menu_merge() -> Result<()> {
    let r = Repo::new()?;
    r.seed();
    let initial = r.repo.history()?[0].id.clone();
    let root = r.repo.commit_details(&initial)?;
    assert_eq!(root.files[0].status, 'A');
    assert!(
        r.repo
            .commit_file_diff(&initial, Some(&root.files[0]))?
            .contains("+line 0")
    );
    r.exec(Operation::CreateBranchFrom {
        name: "feature/ui".into(),
        source: r.branch("master"),
    })?;
    r.exec(Operation::Checkout(r.branch("feature/ui")))?;
    r.git(&["mv", "code.php", "renamed\nю.php"]);
    r.write("new.json", "{}\n");
    r.git(&["add", "."]);
    r.git(&["commit", "-qm", "feature with rename"]);
    let feature = r.branch("feature/ui");
    let details = r.repo.commit_details(&feature.id)?;
    let renamed = details.files.iter().find(|f| f.status == 'R').unwrap();
    assert_eq!(renamed.original, Some("code.php".into()));
    assert_eq!(renamed.path, PathBuf::from("renamed\nю.php"));
    let diff = r.repo.commit_file_diff(&feature.id, Some(renamed))?;
    assert!(diff.contains("rename from code.php"));
    assert!(!diff.contains("new.json"));
    assert_eq!(r.repo.log(Some("refs/heads/master"), 200)?.len(), 1);
    assert_eq!(r.repo.log(None, 200)?.len(), 2);
    r.exec(Operation::Checkout(r.branch("master")))?;
    let feature = r.branch("feature/ui");
    assert!(r.exec(Operation::DeleteBranch(feature.clone())).is_err());
    r.write("main.txt", "main\n");
    r.git(&["add", "."]);
    r.git(&["commit", "-qm", "main divergence"]);
    r.exec(Operation::CreateBranchFrom {
        name: "from-feature".into(),
        source: feature.clone(),
    })?;
    assert_eq!(r.branch("from-feature").id, feature.id);
    assert_eq!(r.repo.status()?.branch, "master");
    r.exec(Operation::Merge(feature.clone()))?;
    let log = r.repo.history()?;
    assert_eq!(log[0].parents.len(), 2);
    let merge = r.repo.commit_details(&log[0].id)?;
    assert!(merge.merge);
    assert!(merge.files.iter().any(|f| f.path == Path::new("new.json")));
    assert!(!merge.files.iter().any(|f| f.path == Path::new("main.txt")));
    r.exec(Operation::DeleteBranch(feature))?;
    assert!(r.exec(Operation::DeleteBranch(r.branch("master"))).is_err());
    let stale = r.repo.status()?;
    r.git(&["branch", "external"]);
    assert!(
        r.repo
            .execute(&Operation::CreateBranch("no-stale".into()), &stale.stamp)
            .is_err()
    );
    Ok(())
}

#[test]
fn update_inactive_branch_remote_checkout_and_guarded_remote_delete() -> Result<()> {
    let r = Repo::new()?;
    r.seed();
    let remote = tempfile::tempdir()?;
    command(remote.path(), &["init", "--bare", "-q", "-b", "master"]);
    r.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
    r.exec(Operation::Push("origin".into()))?;
    r.exec(Operation::CreateBranch("tracking".into()))?;
    r.git(&["branch", "--set-upstream-to=origin/master", "tracking"]);
    let peer = Repo::new()?;
    peer.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
    peer.git(&["fetch", "origin"]);
    peer.git(&["reset", "--hard", "origin/master"]);
    peer.write("remote.txt", "remote\n");
    peer.git(&["add", "."]);
    peer.git(&["commit", "-qm", "remote update"]);
    peer.git(&["push", "origin", "master", "master:topic"]);
    let head = r.branch("master").id;
    r.exec(Operation::Update(r.branch("tracking")))?;
    assert_eq!(r.branch("master").id, head);
    assert_ne!(r.branch("tracking").id, head);
    assert!(!r.path().join("remote.txt").exists());
    r.exec(Operation::Update(r.branch("master")))?;
    assert!(r.path().join("remote.txt").exists());
    r.exec(Operation::Checkout(r.branch("origin/topic")))?;
    assert_eq!(r.repo.status()?.branch, "topic");
    assert_eq!(r.repo.status()?.upstream.as_deref(), Some("origin/topic"));
    assert!(r.path().join("remote.txt").exists());
    r.exec(Operation::Checkout(r.branch("master")))?;
    let stale_remote = r.branch("origin/topic");
    peer.write("later.txt", "later\n");
    peer.git(&["add", "."]);
    peer.git(&["commit", "-qm", "later"]);
    peer.git(&["push", "origin", "master:topic"]);
    assert!(r.exec(Operation::DeleteBranch(stale_remote)).is_err());
    r.exec(Operation::Fetch("origin".into()))?;
    r.exec(Operation::DeleteBranch(r.branch("origin/topic")))?;
    assert!(command(remote.path(), &["for-each-ref", "refs/heads/topic"]).is_empty());
    // Diverged inactive branches must not be reset or checked out by Update.
    r.exec(Operation::Checkout(r.branch("tracking")))?;
    r.write("local.txt", "local\n");
    r.git(&["add", "."]);
    r.git(&["commit", "-qm", "local"]);
    r.exec(Operation::Checkout(r.branch("master")))?;
    peer.git(&["push", "origin", "master"]);
    let before = r.branch("tracking").id;
    assert!(r.exec(Operation::Update(r.branch("tracking"))).is_err());
    assert_eq!(r.branch("tracking").id, before);
    assert_eq!(r.repo.status()?.branch, "master");
    // A linked worktree must keep exclusive ownership of its checked-out branch.
    let worktree_parent = tempfile::tempdir()?;
    let worktree = worktree_parent.path().join("linked\nю");
    r.git(&["worktree", "add", worktree.to_str().unwrap(), "tracking"]);
    let linked = r.branch("tracking");
    assert!(linked.worktree.is_some());
    assert!(r.exec(Operation::Update(linked.clone())).is_err());
    assert!(r.exec(Operation::DeleteBranch(linked.clone())).is_err());
    assert!(r.exec(Operation::Checkout(linked)).is_err());
    Ok(())
}
fn command(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into()
}
#[test]
fn full_context_previews_keep_index_worktree_and_commit_versions_separate() -> Result<()> {
    let r = Repo::new()?;
    r.git(&["config", "core.autocrlf", "false"]);
    let old = format!(
        "<?php\r\n{}\r\n// конец",
        (0..40)
            .map(|i| format!("echo {i};\r\n"))
            .collect::<String>()
    );
    r.write("code.php", &old);
    r.git(&["add", "."]);
    r.git(&["commit", "-qm", "initial"]);
    let new = old
        .replace("echo 10;", "echo 110;")
        .replace("echo 30;", "echo 130;");
    r.write("code.php", &new);
    let change = r.change("code.php");
    let patch = r.repo.patch(&change, Area::Worktree)?;
    assert_eq!(patch.hunks.len(), 2);
    assert!(!patch.text().contains("<?php"));
    let preview = r.repo.preview_patch(&change, Area::Worktree)?;
    assert_eq!(
        preview
            .lines()
            .filter(|line| line.starts_with("@@ "))
            .count(),
        1
    );
    assert_eq!(patch_sources(&preview), [old.clone(), new.clone()]);

    r.exec(Operation::Hunk { patch, index: 0 })?;
    let staged = old.replace("echo 10;", "echo 110;");
    let change = r.change("code.php");
    assert_eq!(
        patch_sources(&r.repo.preview_patch(&change, Area::Index)?),
        [old.clone(), staged.clone()]
    );
    assert_eq!(
        patch_sources(&r.repo.preview_patch(&change, Area::Worktree)?),
        [staged.clone(), new.clone()]
    );
    r.git(&["commit", "-qm", "first change only"]);
    let id = r.repo.history()?[0].id.clone();
    let details = r.repo.commit_details(&id)?;
    let preview = r.repo.commit_file_diff(&id, Some(&details.files[0]))?;
    assert_eq!(patch_sources(&preview), [old, staged]);
    assert_eq!(fs::read_to_string(r.path().join("code.php"))?, new);
    Ok(())
}

// Reconstruct each side of a one-file patch, retaining CRLF and missing EOF LF.
fn patch_sources(patch: &str) -> [String; 2] {
    let mut sources = [String::new(), String::new()];
    let mut body = false;
    let mut previous = ' ';
    for line in patch.split_inclusive('\n') {
        if line.starts_with("@@ ") {
            body = true;
            continue;
        }
        if !body {
            continue;
        }
        if line.starts_with("\\ No newline") {
            for (side, source) in sources.iter_mut().enumerate() {
                if previous == ' ' || previous == ['-', '+'][side] {
                    assert_eq!(source.pop(), Some('\n'));
                }
            }
        } else {
            previous = line.chars().next().unwrap();
            for (side, source) in sources.iter_mut().enumerate() {
                if previous == ' ' || previous == ['-', '+'][side] {
                    source.push_str(&line[1..]);
                }
            }
        }
    }
    sources
}

#[test]
fn partial_stage_unstage_preserves_worktree_and_rejects_stale_diff() -> Result<()> {
    let r = Repo::new()?;
    r.seed();
    let text = fs::read_to_string(r.path().join("code.php"))?
        .replace("line 2\n", "first change\n")
        .replace("line 30\n", "second change\n");
    r.write("code.php", &text);
    let patch = r.repo.patch(&r.change("code.php"), Area::Worktree)?;
    assert_eq!(patch.hunks.len(), 2);
    r.exec(Operation::Hunk {
        patch: patch.clone(),
        index: 0,
    })?;
    let staged = r.git(&["show", ":code.php"]);
    assert!(staged.contains("first change"));
    assert!(!staged.contains("second change"));
    assert_eq!(fs::read_to_string(r.path().join("code.php"))?, text);
    let patch = r.repo.patch(&r.change("code.php"), Area::Index)?;
    r.exec(Operation::Hunk { patch, index: 0 })?;
    assert!(r.git(&["diff", "--cached"]).is_empty());
    let patch = r.repo.patch(&r.change("code.php"), Area::Worktree)?;
    r.write("code.php", text.replace("first change", "external edit"));
    assert!(
        r.exec(Operation::Hunk { patch, index: 0 })
            .unwrap_err()
            .to_string()
            .contains("Diff changed")
    );
    assert!(r.git(&["diff", "--cached"]).is_empty());
    Ok(())
}
#[test]
fn crlf_and_missing_final_newline_survive_partial_stage() -> Result<()> {
    let r = Repo::new()?;
    r.git(&["config", "core.autocrlf", "false"]);
    r.write(
        "code.php",
        (0..35)
            .map(|i| format!("line {i}\r\n"))
            .collect::<String>()
            .trim_end_matches("\r\n"),
    );
    r.git(&["add", "."]);
    r.git(&["commit", "-qm", "initial"]);
    let modified = fs::read_to_string(r.path().join("code.php"))?
        .replace("line 2\r", "first\r")
        .replace("line 34", "last");
    r.write("code.php", &modified);
    let p = r.repo.patch(&r.change("code.php"), Area::Worktree)?;
    assert_eq!(p.hunks.len(), 2);
    r.exec(Operation::Hunk { patch: p, index: 1 })?;
    let staged = r.git(&["show", ":code.php"]);
    assert!(staged.contains("line 2\r\n"));
    assert!(staged.ends_with("last"));
    assert_eq!(fs::read_to_string(r.path().join("code.php"))?, modified);
    Ok(())
}
#[test]
fn whole_files_unborn_rename_delete_binary_and_literal_names() -> Result<()> {
    let r = Repo::new()?;
    for path in ["-new.php", ":(glob)*", "a name\nю.php"] {
        r.write(path, "hello\n");
        r.exec(Operation::Stage(r.change(path)))?;
        r.exec(Operation::Unstage(r.change(path)))?;
        assert_eq!(r.change(path).index, '?');
        r.exec(Operation::Stage(r.change(path)))?;
    }
    r.exec(Operation::Commit(
        "first commit\n\nBody with `literal` $shell".into(),
    ))?;
    r.git(&["mv", "a name\nю.php", "renamed.php"]);
    let c = r.change("renamed.php");
    assert_eq!(c.original, Some(PathBuf::from("a name\nю.php")));
    assert!(r.repo.patch(&c, Area::Index)?.hunks.is_empty());
    r.exec(Operation::Unstage(c))?;
    r.exec(Operation::Stage(r.change("a name\nю.php")))?;
    r.exec(Operation::Stage(r.change("renamed.php")))?;
    r.exec(Operation::Commit("rename".into()))?;
    fs::remove_file(r.path().join("-new.php"))?;
    r.exec(Operation::Stage(r.change("-new.php")))?;
    r.exec(Operation::Unstage(r.change("-new.php")))?;
    assert!(!r.path().join("-new.php").exists());
    r.write("binary.bin", [0, 1, 2, 0, 255]);
    r.exec(Operation::Stage(r.change("binary.bin")))?;
    assert!(
        r.repo
            .patch(&r.change("binary.bin"), Area::Index)?
            .hunks
            .is_empty()
    );
    r.exec(Operation::Unstage(r.change("binary.bin")))?;
    assert_eq!(fs::read(r.path().join("binary.bin"))?, [0, 1, 2, 0, 255]);
    Ok(())
}
#[test]
fn stale_index_locks_and_rejected_hook_are_errors() -> Result<()> {
    let r = Repo::new()?;
    r.seed();
    r.write("new", "new");
    let stale = r.repo.status()?;
    r.git(&["add", "new"]);
    assert!(
        r.repo
            .execute(&Operation::Commit("no".into()), &stale.stamp)
            .is_err()
    );
    let same = Repository::discover(r.path())?;
    let guard = r.repo.lock.lock().unwrap();
    assert!(
        same.execute(&Operation::Fetch("origin".into()), &stale.stamp)
            .unwrap_err()
            .to_string()
            .contains("Another Git")
    );
    drop(guard);
    fs::write(r.path().join(".git/index.lock"), "")?;
    assert!(r.exec(Operation::Unstage(r.change("new"))).is_err());
    fs::remove_file(r.path().join(".git/index.lock"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let hook = r.path().join(".git/hooks/pre-commit");
        fs::write(
            &hook,
            "#!/bin/sh\necho 'fixture hook rejected' >&2\nexit 1\n",
        )?;
        fs::set_permissions(hook, fs::Permissions::from_mode(0o755))?;
        assert!(
            r.exec(Operation::Commit("rejected".into()))
                .unwrap_err()
                .to_string()
                .contains("fixture hook rejected")
        );
        assert_eq!(r.repo.history()?.len(), 1);
        assert!(r.change("new").staged());
    }
    Ok(())
}
#[test]
fn branches_history_and_remote_roundtrip_with_ff_only_rejection() -> Result<()> {
    let r = Repo::new()?;
    r.seed();
    let remote = tempfile::tempdir()?;
    command(remote.path(), &["init", "--bare", "-q", "-b", "master"]);
    r.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
    r.exec(Operation::Push("origin".into()))?;
    assert_eq!(r.repo.status()?.upstream.as_deref(), Some("origin/master"));
    r.exec(Operation::CreateBranch("feature/test".into()))?;
    r.exec(Operation::SwitchBranch("feature/test".into()))?;
    assert_eq!(r.repo.status()?.branch, "feature/test");
    r.exec(Operation::SwitchBranch("master".into()))?;
    let peer = Repo::new()?;
    peer.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
    peer.git(&["fetch", "origin"]);
    peer.git(&["reset", "--hard", "origin/master"]);
    peer.write("peer.txt", "remote update");
    peer.git(&["add", "."]);
    peer.git(&["commit", "-qm", "remote update"]);
    peer.git(&["push", "origin", "master"]);
    r.exec(Operation::Fetch("origin".into()))?;
    assert_eq!(r.repo.status()?.behind, 1);
    r.exec(Operation::Pull)?;
    assert!(r.path().join("peer.txt").exists());
    let log = r.repo.history()?;
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].subject, "remote update");
    assert!(r.repo.commit_diff(&log[0].id)?.contains("+remote update"));
    r.write("local", "local");
    r.exec(Operation::Stage(r.change("local")))?;
    r.exec(Operation::Commit("local".into()))?;
    peer.write("remote", "remote");
    peer.git(&["add", "."]);
    peer.git(&["commit", "-qm", "diverge"]);
    peer.git(&["push", "origin", "master"]);
    assert!(r.exec(Operation::Push("origin".into())).is_err());
    assert!(r.exec(Operation::Pull).is_err());
    assert_eq!(r.repo.status()?.ahead, 1);
    assert_eq!(r.repo.status()?.behind, 1);
    assert_eq!(r.repo.history()?[0].subject, "local");
    Ok(())
}
#[test]
fn merge_conflicts_can_be_opened_and_resolved_without_losing_state() -> Result<()> {
    let r = Repo::new()?;
    r.seed();
    r.git(&["checkout", "-qb", "other"]);
    r.write("code.php", "other\n");
    r.git(&["commit", "-am", "other", "-q"]);
    r.git(&["checkout", "master"]);
    r.write("code.php", "master\n");
    r.git(&["commit", "-am", "master", "-q"]);
    assert!(r.exec(Operation::Merge(r.branch("other"))).is_err());
    assert!(r.change("code.php").conflicted());
    assert!(r.repo.status()?.state.contains("merge"));
    assert!(r.exec(Operation::Commit("not resolved".into())).is_err());
    r.write("code.php", "resolved\n");
    r.exec(Operation::Stage(r.change("code.php")))?;
    r.exec(Operation::Commit("resolved".into()))?;
    assert!(r.repo.status()?.state.is_empty());
    Ok(())
}

#[cfg(unix)]
#[test]
fn non_utf8_paths_modes_and_ssh_auth_errors() -> Result<()> {
    use std::os::unix::{ffi::OsStringExt, fs::PermissionsExt};
    let r = Repo::new()?;
    r.seed();
    let name = OsString::from_vec(b"non-utf8-\xff.txt".to_vec());
    let parsed = parse_status(b"?? non-utf8-\xff.txt\0")?;
    assert_eq!(parsed[0].path, Path::new(&name));
    // APFS requires valid Unicode filenames; byte-preserving IO is exercised on Linux.
    #[cfg(target_os = "linux")]
    {
        fs::write(r.path().join(&name), "text\n")?;
        let change = r
            .repo
            .status()?
            .changes
            .into_iter()
            .find(|c| c.path == Path::new(&name))
            .unwrap();
        r.exec(Operation::Stage(change))?;
        r.exec(Operation::Commit("raw path".into()))?;
        assert!(r.repo.status()?.changes.is_empty());
    }
    r.git(&["config", "core.filemode", "true"]);
    fs::set_permissions(r.path().join("code.php"), fs::Permissions::from_mode(0o755))?;
    let change = r.change("code.php");
    assert!(r.repo.patch(&change, Area::Worktree)?.hunks.is_empty());
    r.exec(Operation::Stage(change))?;
    r.exec(Operation::Unstage(r.change("code.php")))?;
    r.write(
        "deny-ssh.sh",
        "echo 'Permission denied (publickey) - test transport' >&2\nexit 255\n",
    );
    // Use Git's per-repository SSH configuration, without touching process-global credentials.
    r.git(&["config", "core.sshCommand", "sh ./deny-ssh.sh"]);
    r.git(&[
        "remote",
        "add",
        "auth-test",
        "ssh://fixture.invalid/repository.git",
    ]);
    let error = r
        .exec(Operation::Fetch("auth-test".into()))
        .unwrap_err()
        .to_string();
    assert!(error.contains("Permission denied"), "{error}");
    assert!(r.repo.status()?.upstream.is_none());
    Ok(())
}
