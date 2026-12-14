//! Read-only git state for the connected project folder (C14 §3).
//!
//! The app runs `git status --porcelain=v2 --branch` and `git diff HEAD` with
//! `std::process::Command` (no shell, no writes) and sends the result as
//! `workspace.git`. A folder that is not a git repository yields `None`, and a
//! missing `git` binary simply means no git state — nothing here ever fails a
//! meeting.
//!
//! The parsing and truncation are pure functions so they are unit tested
//! without a repository.

use std::path::Path;
use std::process::{Command, Stdio};

/// Largest `diff` sent in `workspace.git` (C14 §3).
pub const MAX_DIFF_BYTES: usize = 60 * 1024;

/// One changed path, as `workspace.git.status` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitStatusEntry {
    /// Path relative to the repository root (POSIX separators).
    pub path: String,
    /// `modified`, `added`, `deleted`, `renamed`, `untracked`, `conflicted`
    /// or `typechange`.
    pub state: String,
}

/// The parsed `git status --porcelain=v2 --branch` output.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GitState {
    /// Current branch, or `HEAD` when detached.
    pub branch: String,
    /// Full commit hash of HEAD.
    pub head: String,
    /// The changed files, in the order git listed them.
    pub status: Vec<GitStatusEntry>,
}

/// The status plus the (capped) diff of one repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSnapshot {
    /// Parsed branch, head and file list.
    pub state: GitState,
    /// `git diff HEAD` capped by [`MAX_DIFF_BYTES`].
    pub diff: String,
}

impl GitSnapshot {
    /// A cheap signature of the working tree, used to decide whether the diff
    /// changed (the status list plus HEAD plus branch).
    pub fn signature(&self) -> String {
        status_signature(&self.state)
    }
}

/// A cheap signature of a parsed status, used by the `workspace.git` debounce.
pub fn status_signature(state: &GitState) -> String {
    let mut out = format!("{}:{}", state.branch, state.head);
    for entry in &state.status {
        out.push('\u{1f}');
        out.push_str(&entry.state);
        out.push('\u{1f}');
        out.push_str(&entry.path);
    }
    out
}

/// Run `git status --porcelain=v2 --branch` in `dir` and parse it.
///
/// Returns `None` when the folder is not a repository or `git` cannot run.
pub fn read_status(dir: &Path) -> Option<GitState> {
    let output = run_git(dir, &["status", "--porcelain=v2", "--branch"])?;
    Some(parse_status(&output))
}

/// A change signature over the status and the per-file diff sizes.
///
/// The status alone would miss an edit to a file that is already listed as
/// modified, so `git diff --numstat` (cheap, no content) is folded in. The full
/// diff is only read once this signature has settled.
pub fn working_tree_signature(dir: &Path) -> Option<String> {
    let status = read_status(dir)?;
    let numstat = run_git(
        dir,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--numstat",
            "HEAD",
        ],
    )
    .unwrap_or_default();
    Some(format!("{}\u{1e}{numstat}", status_signature(&status)))
}

/// Read the status and the diff against HEAD in `dir`.
pub fn read_snapshot(dir: &Path) -> Option<GitSnapshot> {
    let state = read_status(dir)?;
    let diff = read_diff(dir).unwrap_or_default();
    Some(GitSnapshot { state, diff })
}

/// Run `git diff HEAD` in `dir`; the result is capped by [`MAX_DIFF_BYTES`].
pub fn read_diff(dir: &Path) -> Option<String> {
    let output = run_git(
        dir,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "HEAD",
            "--no-color",
        ],
    )?;
    Some(truncate_diff(&output))
}

/// Run one git command read-only. `None` on spawn failure or a non-zero exit.
fn run_git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        // Read-only, and never wait for a credential prompt or a lock.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_PAGER", "cat")
        .arg("-c")
        .arg("core.pager=cat")
        // A repository's own config must never make us run its programs.
        .args(["-c", "core.fsmonitor=false", "-c", "diff.external="])
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Parse `git status --porcelain=v2 --branch`.
///
/// Unknown line types are ignored, so a newer git can add one without breaking
/// the app. Paths are taken verbatim (`core.quotePath` off would be nicer, but
/// the default only escapes unusual names).
pub fn parse_status(text: &str) -> GitState {
    let mut state = GitState::default();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# branch.oid ") {
            let oid = rest.trim();
            if oid != "(initial)" {
                state.head = oid.to_owned();
            }
        } else if let Some(rest) = line.strip_prefix("# branch.head ") {
            let branch = rest.trim();
            state.branch = if branch == "(detached)" {
                "HEAD".to_owned()
            } else {
                branch.to_owned()
            };
        } else if let Some(rest) = line.strip_prefix("1 ") {
            push_entry(&mut state.status, rest);
        } else if let Some(rest) = line.strip_prefix("2 ") {
            // `2 XY sub mH mI mW hH hI Xscore path<sep>origPath`
            let fields: Vec<&str> = rest.split('\t').next().unwrap_or(rest).split(' ').collect();
            let path = fields.get(8).copied().unwrap_or_default();
            if !path.is_empty() {
                state.status.push(GitStatusEntry {
                    path: path.to_owned(),
                    state: "renamed".to_owned(),
                });
            }
        } else if let Some(rest) = line.strip_prefix("u ") {
            let fields: Vec<&str> = rest.split(' ').collect();
            if let Some(path) = fields.get(9) {
                state.status.push(GitStatusEntry {
                    path: (*path).to_owned(),
                    state: "conflicted".to_owned(),
                });
            }
        } else if let Some(path) = line.strip_prefix("? ") {
            state.status.push(GitStatusEntry {
                path: path.to_owned(),
                state: "untracked".to_owned(),
            });
        } else if let Some(path) = line.strip_prefix("! ") {
            state.status.push(GitStatusEntry {
                path: path.to_owned(),
                state: "ignored".to_owned(),
            });
        }
    }
    state
}

/// Push the path and state of a `1 <XY> <sub> … <path>` record.
fn push_entry(out: &mut Vec<GitStatusEntry>, rest: &str) {
    // `rest` starts at the two-letter XY field; the path is the last of the
    // seven whitespace-separated fields that follow it.
    let Some((xy, after_xy)) = rest.split_once(' ') else {
        return;
    };
    let fields: Vec<&str> = after_xy.split(' ').collect();
    let path = fields.get(6).copied().unwrap_or_default();
    if path.is_empty() {
        return;
    }
    out.push(GitStatusEntry {
        path: path.to_owned(),
        state: state_for_xy(xy),
    });
}

/// The single state word for a two-letter porcelain XY field.
fn state_for_xy(xy: &str) -> String {
    let mut chars = xy.chars();
    let index = chars.next().unwrap_or('.');
    let worktree = chars.next().unwrap_or('.');
    let letter = if worktree != '.' { worktree } else { index };
    match letter {
        'A' => "added",
        'D' => "deleted",
        'M' => "modified",
        'T' => "typechange",
        'R' => "renamed",
        'C' => "copied",
        _ => "modified",
    }
    .to_owned()
}

/// Cap a diff at [`MAX_DIFF_BYTES`], ending on a character boundary and with a
/// visible marker so the server knows it was cut.
pub fn truncate_diff(diff: &str) -> String {
    if diff.len() <= MAX_DIFF_BYTES {
        return diff.to_owned();
    }
    const MARKER: &str = "\n… diff truncated at 60 KB …\n";
    let budget = MAX_DIFF_BYTES.saturating_sub(MARKER.len());
    let mut end = budget;
    while end > 0 && !diff.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + MARKER.len());
    out.push_str(&diff[..end]);
    out.push_str(MARKER);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PORCELAIN: &str = concat!(
        "# branch.oid a1b2c3d4e5f\n",
        "# branch.head main\n",
        "# branch.upstream origin/main\n",
        "# branch.ab +1 -0\n",
        "1 .M N... 100644 100644 100644 1111111111 2222222222 src/app.py\n",
        "1 A. N... 100644 100644 100644 0000000000 2222222222 src/added.rs\n",
        "1 D. N... 100644 100644 100644 1111111111 0000000000 gone.txt\n",
        "2 R. N... 100644 100644 100644 1111111111 2222222222 R100 new.rs\told.rs\n",
        "u UU N... 100644 100644 100644 100644 1111111111 2222222222 3333333333 conflict.txt\n",
        "? notes.md\n",
        "? scratch/dir/\n",
    );

    #[test]
    fn porcelain_v2_status_is_parsed() {
        let state = parse_status(PORCELAIN);
        assert_eq!(state.branch, "main");
        assert_eq!(state.head, "a1b2c3d4e5f");
        let entries: Vec<(&str, &str)> = state
            .status
            .iter()
            .map(|entry| (entry.path.as_str(), entry.state.as_str()))
            .collect();
        assert_eq!(
            entries,
            vec![
                ("src/app.py", "modified"),
                ("src/added.rs", "added"),
                ("gone.txt", "deleted"),
                ("new.rs", "renamed"),
                ("conflict.txt", "conflicted"),
                ("notes.md", "untracked"),
                ("scratch/dir/", "untracked"),
            ]
        );
    }

    #[test]
    fn detached_head_and_initial_branch_are_tolerated() {
        let state = parse_status("# branch.oid (initial)\n# branch.head (detached)\n");
        assert_eq!(state.head, "");
        assert_eq!(state.branch, "HEAD");

        // Empty output (a clean repository still prints the branch headers) is
        // safe.
        assert_eq!(parse_status(""), GitState::default());
        // Unknown record types are ignored.
        assert!(parse_status("z something new").status.is_empty());
    }

    #[test]
    fn diff_is_capped_with_a_marker() {
        let short = "diff --git a/x b/x\n";
        assert_eq!(truncate_diff(short), short);
        assert_eq!(truncate_diff(""), "");

        let long = "あ".repeat(MAX_DIFF_BYTES);
        let capped = truncate_diff(&long);
        assert!(capped.len() <= MAX_DIFF_BYTES, "capped to the wire limit");
        assert!(capped.ends_with("diff truncated at 60 KB …\n"));
        // The cut never splits a multi-byte character.
        assert!(capped.is_char_boundary(capped.len()));
        let body = capped.split('\n').next().unwrap_or_default();
        assert!(body.chars().all(|ch| ch == 'あ'));
    }

    #[test]
    fn the_signature_changes_with_the_file_list() {
        let mut state = parse_status(PORCELAIN);
        let first = GitSnapshot {
            state: state.clone(),
            diff: String::new(),
        }
        .signature();
        state.status.push(GitStatusEntry {
            path: "new file.txt".to_owned(),
            state: "untracked".to_owned(),
        });
        let second = GitSnapshot {
            state,
            diff: String::new(),
        }
        .signature();
        assert_ne!(first, second);
    }
}
