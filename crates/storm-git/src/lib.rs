//! System Git service. All methods perform blocking IO and belong on a background worker.
mod branches;
mod history;
mod ignored;
mod patch;
use anyhow::{Context, Result, bail, ensure};
pub use branches::Branch;
pub use history::{Commit, CommitDetails, CommitFile};
pub use ignored::ignored_paths;
pub use patch::{Area, Hunk, Patch};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
    time::Duration,
};
use storm_platform::process::{Output, capture_with_input};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub original: Option<PathBuf>,
    pub index: char,
    pub worktree: char,
}
impl Change {
    pub fn conflicted(&self) -> bool {
        self.index == 'U'
            || self.worktree == 'U'
            || matches!((self.index, self.worktree), ('A', 'A') | ('D', 'D'))
    }
    pub fn staged(&self) -> bool {
        !self.conflicted() && !matches!(self.index, ' ' | '?')
    }
    pub fn unstaged(&self) -> bool {
        self.conflicted() || self.worktree != ' '
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub root: PathBuf,
    pub changes: Vec<Change>,
    pub branch: String,
    pub default_branch: Option<String>,
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub state: String,
    pub branches: Vec<String>,
    pub refs: Vec<Branch>,
    pub remotes: Vec<String>,
    pub stamp: Vec<u8>,
}
#[derive(Clone, Debug)]
pub enum Operation {
    Stage(Change),
    Unstage(Change),
    Hunk { patch: Patch, index: usize },
    Commit(String),
    CreateBranch(String),
    CreateBranchFrom { name: String, source: Branch },
    Checkout(Branch),
    Merge(Branch),
    Update(Branch),
    DeleteBranch(Branch),
    SwitchBranch(String),
    Fetch(String),
    Pull,
    Push(String),
}
impl Operation {
    pub fn changes_worktree(&self) -> bool {
        matches!(
            self,
            Self::SwitchBranch(_) | Self::Checkout(_) | Self::Merge(_) | Self::Pull
        ) || matches!(self, Self::Update(branch) if branch.current)
    }
    pub fn affects_buffer(&self, root: &Path, path: &Path) -> bool {
        match self {
            Self::Stage(c) | Self::Unstage(c) => {
                root.join(&c.path) == path
                    || c.original.as_ref().is_some_and(|p| root.join(p) == path)
            }
            Self::Hunk { patch, .. } => root.join(&patch.change.path) == path,
            Self::Commit(_)
            | Self::SwitchBranch(_)
            | Self::Checkout(_)
            | Self::Merge(_)
            | Self::Pull => true,
            Self::Update(branch) => branch.current,
            _ => false,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Stage(_) => "Stage file",
            Self::Unstage(_) => "Unstage file",
            Self::Hunk { patch, .. } => {
                if patch.area == Area::Index {
                    "Unstage hunk"
                } else {
                    "Stage hunk"
                }
            }
            Self::Commit(_) => "Commit",
            Self::CreateBranch(_) | Self::CreateBranchFrom { .. } => "Create branch",
            Self::Checkout(_) => "Checkout branch",
            Self::Merge(_) => "Merge into current branch",
            Self::Update(_) => "Update branch (fast-forward only)",
            Self::DeleteBranch(_) => "Delete branch",
            Self::SwitchBranch(_) => "Switch branch",
            Self::Fetch(_) => "Fetch",
            Self::Pull => "Pull (fast-forward only)",
            Self::Push(_) => "Push",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Repository {
    pub root: PathBuf,
    lock: Arc<Mutex<()>>,
}
type Locks = Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>;
static LOCKS: OnceLock<Locks> = OnceLock::new();
impl Repository {
    pub fn discover(path: &Path) -> Result<Self> {
        let top = run(
            path,
            &["rev-parse".into(), "--show-toplevel".into()],
            None,
            false,
        )?;
        let root = path_bytes(trim_lf(&top.stdout))?.canonicalize()?;
        let common = run(
            &root,
            &["rev-parse".into(), "--git-common-dir".into()],
            None,
            false,
        )?;
        let common = root
            .join(path_bytes(trim_lf(&common.stdout))?)
            .canonicalize()?;
        let mut locks = LOCKS
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        locks.retain(|_, value| value.strong_count() > 0);
        let lock = locks
            .get(&common)
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| {
                let lock = Arc::new(Mutex::new(()));
                locks.insert(common, Arc::downgrade(&lock));
                lock
            });
        Ok(Self { root, lock })
    }
    pub fn status(&self) -> Result<Status> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.read_status()
    }
    fn read_status(&self) -> Result<Status> {
        let raw = self.bytes(&["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
        let head = self.optional(&["rev-parse", "--verify", "HEAD"]);
        let branch = self
            .optional(&["symbolic-ref", "--quiet", "--short", "HEAD"])
            .unwrap_or_else(|| {
                format!(
                    "detached {}",
                    head.as_deref()
                        .unwrap_or("unborn")
                        .chars()
                        .take(8)
                        .collect::<String>()
                )
            });
        let upstream = self.optional(&[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ]);
        let (ahead, behind) = if upstream.is_some() {
            let counts =
                self.bytes(&["rev-list", "--left-right", "--count", "HEAD...@{upstream}"])?;
            let nums: Vec<usize> = String::from_utf8_lossy(&counts)
                .split_whitespace()
                .filter_map(|s| s.parse().ok())
                .collect();
            (
                nums.first().copied().unwrap_or(0),
                nums.get(1).copied().unwrap_or(0),
            )
        } else {
            (0, 0)
        };
        let mut hash = Sha256::new();
        hash.update(head.as_deref().unwrap_or(""));
        hash.update(branch.as_bytes());
        hash.update(&raw);
        hash.update(self.bytes(&["ls-files", "--stage", "-z"])?);
        let mut states = Vec::new();
        for (marker, label) in [
            ("MERGE_HEAD", "merge"),
            ("CHERRY_PICK_HEAD", "cherry-pick"),
            ("REVERT_HEAD", "revert"),
            ("rebase-merge", "rebase"),
            ("rebase-apply", "rebase/apply"),
        ] {
            let path = self.bytes(&["rev-parse", "--git-path", marker])?;
            if self.root.join(path_bytes(trim_lf(&path))?).exists() {
                states.push(label);
            }
        }
        let changes = parse_status(&raw)?;
        if changes.iter().any(Change::conflicted) {
            states.push("conflicts");
        }
        let refs = self.read_branches()?;
        let default_branch = self.default_branch(&refs);
        for branch in &refs {
            hash.update(format!("{branch:?}"));
        }
        hash.update(states.join(" · "));
        Ok(Status {
            root: self.root.clone(),
            changes,
            branch,
            default_branch,
            head,
            upstream,
            ahead,
            behind,
            state: states.join(" · "),
            branches: refs
                .iter()
                .filter(|b| !b.is_remote())
                .map(|b| b.name.clone())
                .collect(),
            refs,
            remotes: lines(self.bytes(&["remote"])?),
            stamp: hash.finalize().to_vec(),
        })
    }
    pub fn patch(&self, change: &Change, area: Area) -> Result<Patch> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.read_patch(change, area)
    }
    /// Full source context for syntax parsing; the viewer folds unchanged lines.
    /// Partial staging continues to use the independent three-line patch.
    pub fn preview_patch(&self, change: &Change, area: Area) -> Result<String> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        Ok(String::from_utf8_lossy(&self.read_diff(change, area, "--unified=2147483647")?).into())
    }
    pub(crate) fn read_patch(&self, change: &Change, area: Area) -> Result<Patch> {
        Ok(Patch::new(
            change.clone(),
            area,
            self.read_diff(change, area, "--unified=3")?,
        ))
    }
    fn read_diff(&self, change: &Change, area: Area, context: &str) -> Result<Vec<u8>> {
        validate_path(&change.path)?;
        let mut args: Vec<OsString> = [
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--color=never",
            "--no-renames",
            "--full-index",
            context,
            "--inter-hunk-context=0",
            "--diff-algorithm=myers",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ]
        .map(Into::into)
        .into();
        let untracked = change.index == '?';
        if untracked {
            args.extend([
                "--no-index".into(),
                "--".into(),
                "/dev/null".into(),
                change.path.as_os_str().into(),
            ]);
        } else {
            if area == Area::Index {
                args.push("--cached".into());
            }
            args.extend(["--".into(), change.path.as_os_str().into()]);
            if let Some(old) = &change.original {
                validate_path(old)?;
                if area == Area::Index {
                    args.push(old.as_os_str().into());
                }
            }
        }
        let output = raw(&self.root, &args, None, false)?;
        ensure!(
            output.code == Some(0) || untracked && output.code == Some(1),
            "Git diff: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(output.stdout)
    }
    pub fn execute(&self, op: &Operation, stamp: &[u8]) -> Result<String> {
        let _guard = self
            .lock
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Another Git operation is running in this repository"))?;
        let current = self.read_status()?;
        ensure!(
            current.stamp == stamp,
            "Repository changed since this view was loaded. Refresh and retry."
        );
        if let Some(result) = self.execute_branch(op, &current) {
            return result;
        }
        let mut args: Vec<OsString> = Vec::new();
        let mut input = None;
        match op {
            Operation::CreateBranchFrom { .. }
            | Operation::Checkout(_)
            | Operation::Merge(_)
            | Operation::Update(_)
            | Operation::DeleteBranch(_) => unreachable!("handled above"),
            Operation::Stage(c) | Operation::Unstage(c) => {
                ensure!(
                    current.changes.contains(c),
                    "This file changed; refresh and retry"
                );
                validate_path(&c.path)?;
                if matches!(op, Operation::Stage(_)) {
                    args.extend(["add", "-A", "--"].map(Into::into));
                } else if current.head.is_some() {
                    args.extend(["restore", "--staged", "--"].map(Into::into));
                } else {
                    args.extend(["rm", "--cached", "-f", "--"].map(Into::into));
                }
                args.push(c.path.as_os_str().into());
                if let Some(old) = &c.original {
                    validate_path(old)?;
                    if matches!(op, Operation::Unstage(_))
                        || self.root.join(old).exists()
                        || !c.staged()
                    {
                        args.push(old.as_os_str().into());
                    }
                }
            }
            Operation::Hunk { patch, index } => {
                ensure!(
                    current.changes.contains(&patch.change),
                    "File state changed; refresh and retry"
                );
                let fresh = self.read_patch(&patch.change, patch.area)?;
                ensure!(
                    fresh.raw == patch.raw,
                    "Diff changed on disk; refresh before applying a hunk"
                );
                let hunk = fresh
                    .hunks
                    .get(*index)
                    .context("Hunk is unavailable for this file")?;
                args.extend(["apply", "--cached", "--whitespace=nowarn"].map(Into::into));
                if patch.area == Area::Index {
                    args.push("--reverse".into());
                }
                input = Some(hunk.patch.clone());
            }
            Operation::Commit(message) => {
                ensure!(!message.trim().is_empty(), "Enter a commit message");
                ensure!(
                    !current.changes.iter().any(Change::conflicted),
                    "Resolve and stage conflicts before committing"
                );
                ensure!(
                    current.changes.iter().any(Change::staged) || current.state.contains("merge"),
                    "No staged changes"
                );
                args.extend(["commit", "--file=-"].map(Into::into));
                input = Some(message.as_bytes().to_vec());
            }
            Operation::CreateBranch(name) | Operation::SwitchBranch(name) => {
                ensure!(
                    current.state.is_empty(),
                    "Finish the current {} operation first",
                    current.state
                );
                ensure!(
                    !name.starts_with('-') && !name.is_empty(),
                    "Invalid branch name"
                );
                self.bytes(&["check-ref-format", "--branch", name])?;
                if matches!(op, Operation::CreateBranch(_)) {
                    args.extend(["branch", "--", name].map(Into::into));
                } else {
                    ensure!(
                        current.branches.contains(name),
                        "Select an existing local branch"
                    );
                    args.extend(["switch", "--", name].map(Into::into));
                }
            }
            Operation::Fetch(remote) => {
                validate_remote(&current, remote)?;
                args.extend(["fetch", "--", remote].map(Into::into));
            }
            Operation::Pull => {
                ensure!(current.state.is_empty(), "Finish {} first", current.state);
                ensure!(
                    current.upstream.is_some(),
                    "This branch has no upstream. Push it first."
                );
                args.extend(["pull", "--ff-only", "--no-rebase", "--no-autostash"].map(Into::into));
            }
            Operation::Push(remote) => {
                validate_remote(&current, remote)?;
                ensure!(
                    !current.branch.starts_with("detached ") && current.head.is_some(),
                    "Push requires a local branch with commits"
                );
                if current.upstream.is_some() {
                    let configured = self.optional(&[
                        "config",
                        "--get",
                        &format!("branch.{}.remote", current.branch),
                    ]);
                    ensure!(
                        configured.as_deref() == Some(remote),
                        "Choose the upstream remote ({})",
                        configured.unwrap_or_default()
                    );
                    let target = self
                        .optional(&[
                            "config",
                            "--get",
                            &format!("branch.{}.merge", current.branch),
                        ])
                        .context("Missing upstream branch")?;
                    ensure!(
                        target.starts_with("refs/heads/"),
                        "Unsupported upstream ref"
                    );
                    args.extend([
                        "push".into(),
                        "--".into(),
                        remote.into(),
                        format!("HEAD:{target}").into(),
                    ]);
                } else {
                    args.extend([
                        "push".into(),
                        "--set-upstream".into(),
                        "--".into(),
                        remote.into(),
                        format!("HEAD:refs/heads/{}", current.branch).into(),
                    ]);
                }
            }
        }
        let output = run(
            &self.root,
            &args,
            input,
            matches!(
                op,
                Operation::Fetch(_) | Operation::Pull | Operation::Push(_)
            ),
        )?;
        Ok(format!(
            "{} completed\n{}{}",
            op.label(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
        .trim()
        .to_owned())
    }
    fn bytes(&self, args: &[&str]) -> Result<Vec<u8>> {
        Ok(run(
            &self.root,
            &args.iter().map(OsString::from).collect::<Vec<_>>(),
            None,
            false,
        )?
        .stdout)
    }
    fn optional(&self, args: &[&str]) -> Option<String> {
        self.bytes(args).ok().map(|b| {
            String::from_utf8_lossy(&b)
                .trim_end_matches('\n')
                .to_owned()
        })
    }
}
/// Convenience read API for integrations that do not retain a repository handle.
pub fn status(root: &Path) -> Result<Status> {
    Repository::discover(root)?.status()
}
/// Preview the working change, or the index when the working file is unchanged.
pub fn diff(root: &Path, change: &Change) -> Result<String> {
    Repository::discover(root)?
        .patch(
            change,
            if change.unstaged() {
                Area::Worktree
            } else {
                Area::Index
            },
        )
        .map(|patch| patch.text())
}
fn validate_remote(current: &Status, remote: &str) -> Result<()> {
    ensure!(
        !remote.starts_with('-') && current.remotes.iter().any(|r| r == remote),
        "Select a configured remote"
    );
    Ok(())
}
fn raw(root: &Path, args: &[OsString], input: Option<Vec<u8>>, remote: bool) -> Result<Output> {
    let mut argv: Vec<&OsStr> = vec!["--literal-pathspecs".as_ref()];
    argv.extend(args.iter().map(OsString::as_os_str));
    capture_with_input(
        "git".as_ref(),
        &argv,
        root,
        input,
        Duration::from_secs(if remote { 120 } else { 30 }),
    )
}
fn run(root: &Path, args: &[OsString], input: Option<Vec<u8>>, remote: bool) -> Result<Output> {
    let output = raw(root, args, input, remote)?;
    ensure!(
        output.code == Some(0),
        "Git failed ({}):\n{}{}",
        output.code.map_or("signal".into(), |c| c.to_string()),
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    Ok(output)
}
fn lines(bytes: Vec<u8>) -> Vec<String> {
    String::from_utf8_lossy(&bytes)
        .lines()
        .map(str::to_owned)
        .collect()
}
fn trim_lf(bytes: &[u8]) -> &[u8] {
    bytes.strip_suffix(b"\n").unwrap_or(bytes)
}
fn path_bytes(bytes: &[u8]) -> Result<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(PathBuf::from(OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    {
        Ok(PathBuf::from(std::str::from_utf8(bytes)?))
    }
}
fn validate_path(path: &Path) -> Result<()> {
    ensure!(!path.as_os_str().is_empty(), "Empty Git path");
    for component in path.components() {
        match component {
            Component::Normal(p) if p != ".git" => {}
            _ => bail!("Invalid repository path"),
        }
    }
    Ok(())
}
fn parse_status(bytes: &[u8]) -> Result<Vec<Change>> {
    let mut fields = bytes.split(|b| *b == 0).filter(|s| !s.is_empty());
    let mut changes = Vec::new();
    while let Some(field) = fields.next() {
        ensure!(
            field.len() >= 4 && field[2] == b' ',
            "Invalid Git status record"
        );
        let (index, worktree) = (field[0] as char, field[1] as char);
        let original = if matches!(index, 'R' | 'C') || matches!(worktree, 'R' | 'C') {
            Some(path_bytes(fields.next().context("Missing rename source")?)?)
        } else {
            None
        };
        changes.push(Change {
            path: path_bytes(&field[3..])?,
            original,
            index,
            worktree,
        });
    }
    Ok(changes)
}
#[cfg(test)]
mod tests;
