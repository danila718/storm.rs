use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub reference: String,
    pub name: String,
    pub id: String,
    pub current: bool,
    pub upstream: Option<String>,
    pub remote: Option<String>,
    pub remote_ref: Option<String>,
    pub worktree: Option<PathBuf>,
}
impl Branch {
    pub fn is_remote(&self) -> bool {
        self.reference.starts_with("refs/remotes/")
    }
}
impl Repository {
    /// Resolve from locally recorded remote HEADs; never contact the network to
    /// populate the branch list. Prefer origin, then the current branch's remote.
    pub(super) fn default_branch(&self, branches: &[Branch]) -> Option<String> {
        let mut remotes: Vec<_> = branches.iter().filter_map(|b| b.remote.clone()).collect();
        remotes.sort();
        remotes.dedup();
        let current_remote = branches
            .iter()
            .find(|b| b.current)
            .and_then(|b| b.remote.as_deref());
        remotes.sort_by_key(|r| {
            if r == "origin" {
                0
            } else if Some(r.as_str()) == current_remote {
                1
            } else {
                2
            }
        });
        for remote in remotes {
            if let Some(target) = self.optional(&[
                "symbolic-ref",
                "--quiet",
                &format!("refs/remotes/{remote}/HEAD"),
            ]) && let Some(branch) = branches.iter().find(|b| b.reference == target)
            {
                return Some(
                    branch
                        .remote_ref
                        .as_ref()
                        .filter(|reference| branches.iter().any(|b| &b.reference == *reference))
                        .unwrap_or(&branch.reference)
                        .clone(),
                );
            }
        }
        // init.defaultBranch is only a fallback when an existing local branch
        // matches it; it does not override the remote repository's HEAD.
        self.optional(&["config", "--get", "init.defaultBranch"])
            .into_iter()
            .chain(["main".into(), "master".into()])
            .map(|name| format!("refs/heads/{name}"))
            .find(|reference| branches.iter().any(|b| &b.reference == reference))
    }
    pub(super) fn read_branches(&self) -> Result<Vec<Branch>> {
        let bytes = self.bytes(&["for-each-ref", "--format=%(refname)%00%(refname:short)%00%(objectname)%00%(HEAD)%00%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(worktreepath)%00%(symref)%00", "refs/heads/", "refs/remotes/"])?;
        let mut remotes = lines(self.bytes(&["remote"])?);
        remotes.sort_by_key(|r| std::cmp::Reverse(r.len()));
        let mut branches = vec![];
        let fields: Vec<_> = bytes.split(|b| *b == 0).collect();
        for f in fields.as_chunks::<9>().0 {
            if !f[8].is_empty() {
                continue;
            } // remote HEAD is an alias, not a branch
            let text = |i: usize| -> Result<String> {
                Ok(std::str::from_utf8(if i == 0 {
                    f[i].strip_prefix(b"\n").unwrap_or(f[i])
                } else {
                    f[i]
                })?
                .to_owned())
            };
            let optional = |i: usize| -> Result<Option<String>> {
                (!f[i].is_empty()).then(|| text(i)).transpose()
            };
            let reference = text(0)?;
            let mut remote = optional(5)?;
            let mut remote_ref = optional(6)?;
            if let Some(short) = reference.strip_prefix("refs/remotes/")
                && let Some(name) = remotes.iter().find(|r| short.starts_with(&format!("{r}/")))
            {
                remote = Some(name.clone());
                remote_ref = Some(format!("refs/heads/{}", &short[name.len() + 1..]));
            }
            branches.push(Branch {
                name: reference
                    .strip_prefix("refs/heads/")
                    .or_else(|| reference.strip_prefix("refs/remotes/"))
                    .unwrap_or(&reference)
                    .to_owned(),
                reference,
                id: text(2)?,
                current: f[3] == b"*",
                upstream: optional(4)?,
                remote,
                remote_ref,
                worktree: (!f[7].is_empty()).then(|| path_bytes(f[7])).transpose()?,
            });
        }
        Ok(branches)
    }
    pub(super) fn execute_branch(
        &self,
        op: &Operation,
        current: &Status,
    ) -> Option<Result<String>> {
        let branch = match op {
            Operation::CreateBranchFrom { source, .. } => source,
            Operation::Checkout(b)
            | Operation::Merge(b)
            | Operation::Update(b)
            | Operation::DeleteBranch(b) => b,
            _ => return None,
        };
        Some((|| {
            ensure!(
                current.refs.contains(branch),
                "Branch changed since the menu opened. Refresh and retry."
            );
            ensure!(
                current.state.is_empty(),
                "Finish the current {} operation first",
                current.state
            );
            let mut network = false;
            let args: Vec<OsString> = match op {
                Operation::CreateBranchFrom { name, .. } => {
                    ensure!(
                        !name.is_empty() && !name.starts_with('-'),
                        "Invalid branch name"
                    );
                    self.bytes(&["check-ref-format", &format!("refs/heads/{name}")])?;
                    ["branch", "--no-track", "--", name, &branch.id]
                        .map(Into::into)
                        .into()
                }
                Operation::Checkout(_) if !branch.is_remote() => {
                    ensure!(!branch.current, "Already on this branch");
                    ensure!(
                        branch.worktree.is_none(),
                        "This branch is checked out in another worktree"
                    );
                    ["switch", "--", &branch.name].map(Into::into).into()
                }
                Operation::Checkout(_) => {
                    self.validate_remote_branch(branch, current)?;
                    let name = branch
                        .remote_ref
                        .as_deref()
                        .and_then(|r| r.strip_prefix("refs/heads/"))
                        .context("No remote branch mapping")?;
                    ensure!(
                        !current.branches.iter().any(|b| b == name),
                        "Local branch {name} already exists. Checkout that local branch instead."
                    );
                    ["switch", "--track", "-c", name, &branch.reference]
                        .map(Into::into)
                        .into()
                }
                Operation::Merge(_) => {
                    ensure!(
                        !current.branch.starts_with("detached ") && current.head.is_some(),
                        "Checkout a local branch before merging"
                    );
                    ensure!(
                        current.changes.is_empty(),
                        "Commit or stash working changes before merging"
                    );
                    // Resolve exactly the revision shown in the confirmation, even if a ref moves.
                    ["merge", "--no-edit", "--no-autostash", "--", &branch.id]
                        .map(Into::into)
                        .into()
                }
                Operation::Update(_) if branch.is_remote() => {
                    self.validate_remote_branch(branch, current)?;
                    network = true;
                    ["fetch", "--", branch.remote.as_deref().unwrap()]
                        .map(Into::into)
                        .into()
                }
                Operation::Update(_) => return self.update_local_branch(branch, current),
                Operation::DeleteBranch(_) if !branch.is_remote() => {
                    ensure!(
                        !branch.current && branch.worktree.is_none(),
                        "Cannot delete a checked-out branch"
                    );
                    ["branch", "-d", "--", &branch.name].map(Into::into).into()
                }
                Operation::DeleteBranch(_) => {
                    self.validate_remote_branch(branch, current)?;
                    network = true;
                    let reference = branch.remote_ref.as_deref().unwrap();
                    vec![
                        "push".into(),
                        format!("--force-with-lease={reference}:{}", branch.id).into(),
                        "--".into(),
                        branch.remote.as_ref().unwrap().into(),
                        format!(":{reference}").into(),
                    ]
                }
                _ => unreachable!(),
            };
            let output = run(&self.root, &args, None, network)?;
            if let Operation::CreateBranchFrom { name, .. } = op {
                return Ok(format!("Created branch {name} from {}", branch.name));
            }
            Ok(format!(
                "{}: {}\n{}{}",
                op.label(),
                branch.name,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            )
            .trim()
            .to_owned())
        })())
    }
    fn validate_remote_branch(&self, branch: &Branch, current: &Status) -> Result<()> {
        let remote = branch
            .remote
            .as_deref()
            .context("Remote branch has no configured remote")?;
        validate_remote(current, remote)?;
        // Do not guess the destination for custom fetch refspecs.
        let expected = format!("refs/heads/*:refs/remotes/{remote}/*");
        let specs = self.bytes(&["config", "--get-all", &format!("remote.{remote}.fetch")])?;
        ensure!(
            String::from_utf8_lossy(&specs)
                .lines()
                .any(|s| s.trim_start_matches('+') == expected),
            "Custom remote mapping: use the terminal for this operation"
        );
        Ok(())
    }
    fn update_local_branch(&self, branch: &Branch, current: &Status) -> Result<String> {
        let upstream = branch
            .upstream
            .as_deref()
            .context("This branch has no upstream")?;
        let remote = branch
            .remote
            .as_deref()
            .context("This branch has no upstream remote")?;
        ensure!(
            branch.current || branch.worktree.is_none(),
            "This branch is checked out in another worktree"
        );
        if branch.current {
            ensure!(
                current.changes.is_empty(),
                "Commit or stash working changes before updating"
            );
            let output = run(
                &self.root,
                &["pull", "--ff-only", "--no-rebase", "--no-autostash"].map(Into::into),
                None,
                true,
            )?;
            return Ok(format!(
                "Updated {}\n{}{}",
                branch.name,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        if remote != "." {
            validate_remote(current, remote)?;
            run(
                &self.root,
                &["fetch", "--", remote].map(Into::into),
                None,
                true,
            )?;
        }
        let fresh = self
            .read_branches()?
            .into_iter()
            .find(|b| b.reference == branch.reference)
            .context("Branch no longer exists")?;
        ensure!(
            fresh.id == branch.id && fresh.worktree.is_none(),
            "Branch changed or was checked out while fetching; retry"
        );
        let target = self
            .optional(&["rev-parse", "--verify", upstream])
            .context("Upstream branch no longer exists")?;
        let ancestry = raw(
            &self.root,
            &["merge-base", "--is-ancestor", &branch.id, &target].map(Into::into),
            None,
            false,
        )?;
        ensure!(
            ancestry.code == Some(0),
            "Branch diverged from upstream; fast-forward update is unavailable"
        );
        self.bytes(&[
            "update-ref",
            "-m",
            "storm: fast-forward from upstream",
            &branch.reference,
            &target,
            &branch.id,
        ])?;
        Ok(format!(
            "Updated {} from upstream without switching branches",
            branch.name
        ))
    }
}
