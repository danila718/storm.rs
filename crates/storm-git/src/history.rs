use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub date: String,
    pub subject: String,
    pub decorations: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitFile {
    pub path: PathBuf,
    pub original: Option<PathBuf>,
    pub status: char,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDetails {
    pub id: String,
    pub message: String,
    pub files: Vec<CommitFile>,
    pub merge: bool,
}
fn validate_id(id: &str) -> Result<()> {
    ensure!(
        matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid commit id"
    );
    Ok(())
}
impl Repository {
    pub fn history(&self) -> Result<Vec<Commit>> {
        self.log(Some("HEAD"), 100)
    }
    /// None shows all local/remote refs, including a detached HEAD.
    pub fn log(&self, reference: Option<&str>, limit: usize) -> Result<Vec<Commit>> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let has_head = self.optional(&["rev-parse", "--verify", "HEAD"]).is_some();
        if !has_head && (reference == Some("HEAD") || self.read_branches()?.is_empty()) {
            return Ok(vec![]);
        }
        if let Some(reference) = reference {
            ensure!(
                reference == "HEAD"
                    || self
                        .read_branches()?
                        .iter()
                        .any(|b| b.reference == reference),
                "Branch no longer exists; refresh the log"
            );
        }
        let count = format!("-{}", limit.clamp(1, 2000));
        let mut args = vec![
            "log",
            &count,
            "--topo-order",
            "--format=%H%x00%P%x00%an%x00%aI%x00%s%x00%D",
            "-z",
        ];
        if let Some(reference) = reference {
            args.extend(["--end-of-options", reference, "--"]);
        } else {
            args.push("--all");
            if has_head {
                args.push("HEAD");
            }
            args.push("--");
        }
        let bytes = self.bytes(&args)?;
        let fields: Vec<_> = bytes.split(|b| *b == 0).collect();
        Ok(fields
            .as_chunks::<6>()
            .0
            .iter()
            .map(|p| Commit {
                id: String::from_utf8_lossy(p[0]).into(),
                parents: String::from_utf8_lossy(p[1])
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect(),
                author: String::from_utf8_lossy(p[2]).into(),
                date: String::from_utf8_lossy(p[3]).into(),
                subject: String::from_utf8_lossy(p[4]).into(),
                decorations: String::from_utf8_lossy(p[5]).into(),
            })
            .collect())
    }
    pub fn commit_details(&self, id: &str) -> Result<CommitDetails> {
        validate_id(id)?;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let parents = self.bytes(&["show", "-s", "--format=%P", id, "--"])?;
        let parents: Vec<_> = std::str::from_utf8(&parents)?.split_whitespace().collect();
        let bytes = if let Some(parent) = parents.first() {
            self.bytes(&[
                "diff",
                "--name-status",
                "-z",
                "--find-renames",
                "--no-ext-diff",
                parent,
                id,
                "--",
            ])?
        } else {
            self.bytes(&[
                "diff-tree",
                "--root",
                "--no-commit-id",
                "-r",
                "--name-status",
                "-z",
                "--find-renames",
                id,
                "--",
            ])?
        };
        let mut fields = bytes.split(|b| *b == 0).filter(|b| !b.is_empty());
        let mut files = vec![];
        while let Some(status) = fields.next() {
            let status = status[0] as char;
            let first = path_bytes(fields.next().context("Missing commit path")?)?;
            let (path, original) = if matches!(status, 'R' | 'C') {
                (
                    path_bytes(fields.next().context("Missing rename target")?)?,
                    Some(first),
                )
            } else {
                (first, None)
            };
            validate_path(&path)?;
            files.push(CommitFile {
                path,
                original,
                status,
            });
        }
        let message =
            String::from_utf8_lossy(&self.bytes(&["show", "-s", "--format=%B", id, "--"])?)
                .trim_end()
                .to_owned();
        Ok(CommitDetails {
            id: id.into(),
            message,
            files,
            merge: parents.len() > 1,
        })
    }
    pub fn commit_diff(&self, id: &str) -> Result<String> {
        self.commit_file_diff(id, None)
    }
    /// Full-context preview. Merge commits compare against their first parent.
    pub fn commit_file_diff(&self, id: &str, file: Option<&CommitFile>) -> Result<String> {
        validate_id(id)?;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let parents = self.bytes(&["show", "-s", "--format=%P", id, "--"])?;
        let parent = std::str::from_utf8(&parents)?.split_whitespace().next();
        let mut args: Vec<OsString> = if let Some(parent) = parent {
            [
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--color=never",
                "--find-renames",
                "--unified=2147483647",
                parent,
                id,
                "--",
            ]
            .map(Into::into)
            .into()
        } else {
            [
                "show",
                "--format=",
                "--no-ext-diff",
                "--no-textconv",
                "--color=never",
                "--find-renames",
                "--unified=2147483647",
                "--root",
                id,
                "--",
            ]
            .map(Into::into)
            .into()
        };
        if let Some(file) = file {
            validate_path(&file.path)?;
            args.push(file.path.as_os_str().into());
            if let Some(old) = &file.original {
                validate_path(old)?;
                args.push(old.as_os_str().into());
            }
        }
        Ok(String::from_utf8_lossy(&run(&self.root, &args, None, false)?.stdout).into())
    }
}
