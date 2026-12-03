use crate::Change;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Worktree,
    Index,
}
#[derive(Clone, Debug)]
pub struct Hunk {
    pub header: String,
    pub(crate) patch: Vec<u8>,
}
#[derive(Clone, Debug)]
pub struct Patch {
    pub change: Change,
    pub area: Area,
    pub raw: Vec<u8>,
    pub hunks: Vec<Hunk>,
}
impl Patch {
    pub(crate) fn new(change: Change, area: Area, raw: Vec<u8>) -> Self {
        let mut hunks = Vec::new();
        let lines: Vec<_> = raw.split_inclusive(|b| *b == b'\n').collect();
        // Whole-file operations handle additions, removals, renames, modes, links and binaries.
        let eligible = !change.conflicted()
            && change.original.is_none()
            && !matches!(change.index, '?' | 'A' | 'D' | 'T')
            && !matches!(change.worktree, 'D' | 'T')
            && lines
                .iter()
                .filter(|l| l.starts_with(b"diff --git "))
                .count()
                == 1
            && lines.iter().any(|l| {
                l.starts_with(b"index ") && l.ends_with(b" 100644\n")
                    || l.starts_with(b"index ") && l.ends_with(b" 100755\n")
            })
            && !lines.iter().any(|l| {
                l.starts_with(b"old mode ")
                    || l.starts_with(b"new mode ")
                    || l.starts_with(b"Binary files ")
                    || l.starts_with(b"GIT binary patch")
            });
        if eligible {
            let mut offsets = Vec::new();
            let mut pos = 0;
            for line in &lines {
                if line.starts_with(b"@@ ") {
                    offsets.push((pos, String::from_utf8_lossy(line).trim_end().to_owned()));
                }
                pos += line.len();
            }
            if let Some((header_end, _)) = offsets.first() {
                for (i, (start, header)) in offsets.iter().enumerate() {
                    let end = offsets.get(i + 1).map_or(raw.len(), |(p, _)| *p);
                    let mut patch = raw[..*header_end].to_vec();
                    patch.extend_from_slice(&raw[*start..end]);
                    hunks.push(Hunk {
                        header: header.clone(),
                        patch,
                    });
                }
            }
        }
        Self {
            change,
            area,
            raw,
            hunks,
        }
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.raw).into_owned()
    }
}
