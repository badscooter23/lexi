//! The `git` command, for agents that write (`docs/agent-design.md` §4):
//! each such agent works in a worktree of the session's repository, its
//! changes are committed there each turn, and **Apply** puts them into your
//! workspace with `git apply`. Every call runs `git -C DIR` with the
//! repository's hooks off (a path that never exists), so a project's hooks
//! don't run on Lexi's worktrees and commits, and without the `GIT_*`
//! variables that would point it at another repository.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::config;

/// Lexi's commits in a worktree: this name and address, never signed.
const AUTHOR: [&str; 6] = [
    "-c",
    "user.name=Lexi",
    "-c",
    "user.email=lexi@localhost",
    "-c",
    "commit.gpgsign=false",
];

/// `git -C dir`: with the repository's hooks off, unless `hooks` (the
/// commit and push Lexi makes as you when it ships an effort,
/// `docs/efforts-design.md` §4.3).
fn command(dir: &Path, hooks: bool) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir);
    if !hooks {
        let no_hooks = config::lexi_home().join("sessions").join(".no-hooks");
        c.arg("-c")
            .arg(format!("core.hooksPath={}", no_hooks.display()));
    }
    c.arg("-c").arg("core.quotepath=false");
    for v in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_PREFIX",
    ] {
        c.env_remove(v);
    }
    c.env("GIT_TERMINAL_PROMPT", "0");
    c
}

/// `git -C dir args…` with `input` on stdin: its output, or what it said
/// (or that git couldn't be run) as the error.
pub(crate) fn run_with(dir: &Path, args: &[&str], input: Option<&[u8]>) -> Result<String, String> {
    run_cmd(command(dir, false), args, input)
}

/// [`run_with`] as you: your hooks run (a failing one is the error).
pub(crate) fn run_as_you(
    dir: &Path,
    args: &[&str],
    input: Option<&[u8]>,
) -> Result<String, String> {
    run_cmd(command(dir, true), args, input)
}

fn run_cmd(mut c: Command, args: &[&str], input: Option<&[u8]>) -> Result<String, String> {
    c.args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            "git isn't installed (or isn't on PATH): agents that write need it".to_string()
        }
        _ => format!("couldn't run git: {e}"),
    })?;
    if let (Some(bytes), Some(mut stdin)) = (input, child.stdin.take()) {
        let bytes = bytes.to_vec();
        // Written on its own thread, so a large patch can't fill the pipe
        // while git's output does.
        std::thread::spawn(move || {
            let _ = stdin.write_all(&bytes);
        });
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("couldn't run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        // A hook's complaint may be on either stream.
        let mut err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if err.is_empty() {
            err = said;
        }
        Err(if err.is_empty() {
            format!("git {} failed", args.first().unwrap_or(&""))
        } else {
            err
        })
    }
}

pub(crate) fn run(dir: &Path, args: &[&str]) -> Result<String, String> {
    run_with(dir, args, None)
}

/// A folder's repository: `(top level, the folder's path inside it — "" or
/// ending in "/", HEAD's commit)`. An error when it isn't in a git
/// repository, or the repository has no commit yet.
pub(crate) fn repo_of(dir: &Path) -> Result<(PathBuf, String, String), String> {
    let top = run(dir, &["rev-parse", "--show-toplevel"]).map_err(|e| {
        if e.contains("not a git repository") {
            format!(
                "{} isn't in a git repository: agents that write need one (each works in a worktree of it)",
                dir.display()
            )
        } else {
            e
        }
    })?;
    let prefix = run(dir, &["rev-parse", "--show-prefix"])?;
    let head = run(dir, &["rev-parse", "--verify", "-q", "HEAD^{commit}"]).map_err(|_| {
        format!(
            "{} has no commit yet: agents that write start from the last commit",
            dir.display()
        )
    })?;
    Ok((
        PathBuf::from(top.trim()),
        prefix.trim().to_string(),
        head.trim().to_string(),
    ))
}

/// Add a worktree at `path` on branch `branch` (made, or reset, at `base`).
pub(crate) fn add_worktree(
    repo: &Path,
    path: &Path,
    branch: &str,
    base: &str,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let p = path.to_string_lossy().to_string();
    run(repo, &["worktree", "add", "-q", "-B", branch, &p, base]).map(|_| ())
}

/// Remove a worktree and its branch; whatever git can't remove is deleted,
/// and the repository forgets worktrees that are gone.
pub(crate) fn remove_worktree(repo: Option<&Path>, path: &Path, branch: &str) {
    remove_worktree_only(repo, path);
    if let Some(repo) = repo.filter(|r| r.is_dir()) {
        let _ = run(repo, &["branch", "-D", branch]);
    }
}

/// Remove a worktree, keeping its branch.
pub(crate) fn remove_worktree_only(repo: Option<&Path>, path: &Path) {
    if let Some(repo) = repo.filter(|r| r.is_dir()) {
        let p = path.to_string_lossy().to_string();
        let _ = run(repo, &["worktree", "remove", "--force", &p]);
    }
    if path.exists() {
        let _ = std::fs::remove_dir_all(path);
    }
    if let Some(repo) = repo.filter(|r| r.is_dir()) {
        let _ = run(repo, &["worktree", "prune"]);
    }
}

/// What a diff changes: `(files, insertions, deletions)`, from `git diff
/// --numstat` (a binary file counts as a file, with no lines).
pub(crate) fn numstat(text: &str) -> (Vec<String>, u64, u64) {
    let mut files = Vec::new();
    let (mut ins, mut del) = (0, 0);
    for line in text.lines() {
        let mut it = line.splitn(3, '\t');
        let (Some(a), Some(d), Some(f)) = (it.next(), it.next(), it.next()) else {
            continue;
        };
        ins += a.parse::<u64>().unwrap_or(0);
        del += d.parse::<u64>().unwrap_or(0);
        files.push(f.to_string());
    }
    (files, ins, del)
}

/// The longest patch [`file_diffs`] returns for one file, in characters.
pub(crate) const FILE_PATCH_CHARS: usize = 200_000;

/// What changed from `from` to `to`, file by file, for a diff viewer:
/// `[{path, status: added|deleted|modified, insertions, deletions, binary,
/// patch, cut}]` (in path order; a patch past `max` characters is cut, with
/// `cut: true`), and the totals `(insertions, deletions)`.
pub(crate) fn file_diffs(
    dir: &Path,
    from: &str,
    to: &str,
    max: usize,
) -> Result<(Vec<serde_json::Value>, u64, u64), String> {
    let q = ["-c", "core.quotePath=false"];
    let with = |rest: &[&str]| -> Result<String, String> {
        let mut args: Vec<&str> = q.to_vec();
        args.extend_from_slice(rest);
        run(dir, &args)
    };
    let stat = with(&["diff", "--numstat", "--no-renames", from, to])?;
    let names = with(&["diff", "--name-status", "--no-renames", from, to])?;
    let patch = with(&["diff", "--no-renames", "--no-color", from, to])?;
    let status: Vec<&str> = names.lines().filter_map(|l| l.split('\t').next()).collect();
    // The patch, one section per file, in the same order as --numstat.
    let mut sections: Vec<String> = Vec::new();
    for line in patch.split_inclusive('\n') {
        if line.starts_with("diff --git ") || sections.is_empty() {
            sections.push(String::new());
        }
        if let Some(last) = sections.last_mut() {
            last.push_str(line);
        }
    }
    let lines: Vec<&str> = stat.lines().filter(|l| !l.is_empty()).collect();
    let in_order = sections.len() == lines.len();
    let (mut ins, mut del) = (0, 0);
    let mut files = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let mut it = line.splitn(3, '\t');
        let (Some(a), Some(d), Some(path)) = (it.next(), it.next(), it.next()) else {
            continue;
        };
        let binary = a == "-";
        let (a, d) = (a.parse::<u64>().unwrap_or(0), d.parse::<u64>().unwrap_or(0));
        ins += a;
        del += d;
        let mut text = if in_order {
            sections[i].clone()
        } else {
            with(&["diff", "--no-renames", "--no-color", from, to, "--", path]).unwrap_or_default()
        };
        let cut = text.chars().count() > max;
        if cut {
            text = text.chars().take(max).collect();
        }
        let kind = match status.get(i).map(|s| s.chars().next().unwrap_or('M')) {
            Some('A') => "added",
            Some('D') => "deleted",
            _ => "modified",
        };
        files.push(serde_json::json!({
            "path": path,
            "status": kind,
            "insertions": a,
            "deletions": d,
            "binary": binary,
            "patch": text,
            "cut": cut,
        }));
    }
    Ok((files, ins, del))
}

/// Commit everything changed in a worktree as `message`: the new commit
/// and its parent, or None when nothing changed.
pub(crate) fn commit_all(
    worktree: &Path,
    message: &str,
) -> Result<Option<(String, String)>, String> {
    run(worktree, &["add", "-A"])?;
    if run(worktree, &["diff", "--cached", "--quiet"]).is_ok() {
        return Ok(None);
    }
    let parent = run(worktree, &["rev-parse", "HEAD"])?.trim().to_string();
    let mut args: Vec<&str> = AUTHOR.to_vec();
    args.extend(["commit", "-q", "--no-verify", "-m", message]);
    run(worktree, &args)?;
    let commit = run(worktree, &["rev-parse", "HEAD"])?.trim().to_string();
    Ok(Some((commit, parent)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numstat_counts_files_and_lines() {
        let (files, ins, del) = numstat("3\t1\tsrc/a.rs\n-\t-\timg.png\n0\t4\tb c.txt\n");
        assert_eq!(files, ["src/a.rs", "img.png", "b c.txt"]);
        assert_eq!((ins, del), (3, 5));
    }
}
