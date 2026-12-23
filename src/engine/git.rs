//! Working-tree summary for the pane header, read from `git status`.

use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitStatus {
    /// Branch name, or a short commit id when HEAD is detached.
    pub branch: String,
    pub ahead: u32,
    pub behind: u32,
    pub staged: u32,
    pub modified: u32,
    pub untracked: u32,
    pub conflicted: u32,
}

impl GitStatus {
    pub fn is_clean(&self) -> bool {
        self.staged + self.modified + self.untracked + self.conflicted == 0
    }

    /// Blocking: call from a background thread. `None` outside a repository.
    pub fn read(cwd: &Path) -> Option<Self> {
        let output = Command::new("git")
            // Never take the index lock away from a command the user is running.
            .arg("--no-optional-locks")
            .arg("-C")
            .arg(cwd)
            .args(["status", "--porcelain=v2", "--branch"])
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| Self::parse(&String::from_utf8_lossy(&output.stdout)))
    }

    fn parse(porcelain: &str) -> Self {
        let mut status = Self::default();
        let mut oid = "";
        for line in porcelain.lines() {
            if let Some(value) = line.strip_prefix("# branch.oid ") {
                oid = value;
            } else if let Some(value) = line.strip_prefix("# branch.head ") {
                status.branch = value.to_string();
            } else if let Some(value) = line.strip_prefix("# branch.ab ") {
                for part in value.split_whitespace() {
                    if let Some(n) = part.strip_prefix('+') {
                        status.ahead = n.parse().unwrap_or(0);
                    } else if let Some(n) = part.strip_prefix('-') {
                        status.behind = n.parse().unwrap_or(0);
                    }
                }
            } else if line.starts_with("1 ") || line.starts_with("2 ") {
                // "XY": X is the index, Y the working tree, "." means unchanged.
                let mut xy = line[2..].chars();
                status.staged += u32::from(xy.next() != Some('.'));
                status.modified += u32::from(xy.next() != Some('.'));
            } else if line.starts_with("u ") {
                status.conflicted += 1;
            } else if line.starts_with("? ") {
                status.untracked += 1;
            }
        }
        if status.branch == "(detached)" {
            status.branch = oid.chars().take(7).collect();
        }
        status
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_branch_divergence_and_change_counts() {
        let status = GitStatus::parse(
            "# branch.oid 65ff406aaaa\n\
             # branch.head main\n\
             # branch.ab +2 -1\n\
             1 M. N... 100644 100644 100644 a b staged.rs\n\
             1 .M N... 100644 100644 100644 a b edited.rs\n\
             1 MM N... 100644 100644 100644 a b both.rs\n\
             u UU N... 100644 100644 100644 100644 a b c clash.rs\n\
             ? new.rs\n",
        );
        assert_eq!(
            status,
            GitStatus {
                branch: "main".into(),
                ahead: 2,
                behind: 1,
                staged: 2,
                modified: 2,
                untracked: 1,
                conflicted: 1,
            }
        );
        assert!(!status.is_clean());
    }

    #[test]
    fn detached_head_shows_the_commit() {
        let status = GitStatus::parse("# branch.oid 65ff406aaaa\n# branch.head (detached)\n");
        assert_eq!(status.branch, "65ff406");
        assert!(status.is_clean());
    }
}
