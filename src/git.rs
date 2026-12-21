//! Git integration through the `git` CLI, so the user's own SSH keys,
//! credential helpers and config all apply. Every command runs off the UI thread.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::settings::GitSettings;

#[derive(Default, Clone)]
pub struct Status {
    pub repo: bool,
    pub branch: String,
    pub upstream: bool,
    pub remote: bool,
    pub ahead: u32,
    pub behind: u32,
    /// Absolute path → one-letter status (M, A, D, R, U = untracked, C = conflict).
    pub changes: Vec<(PathBuf, char)>,
    /// A pull stopped half-way on conflicts.
    pub op: Option<Op>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Op {
    Rebase,
    Merge,
}

impl Status {
    pub fn conflicts(&self) -> impl Iterator<Item = &PathBuf> {
        self.changes.iter().filter(|c| c.1 == 'C').map(|c| &c.0)
    }
}

enum Msg {
    Status(Status),
    Done { what: String, result: Result<String, String>, touched_files: bool },
    Diff(PathBuf, String),
    Config(RepoConfig),
}

/// Per-repository settings shown in Settings → Git.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct RepoConfig {
    pub name: String,
    pub email: String,
    /// URL of `origin`, empty when there's none.
    pub remote: String,
}

pub struct Git {
    root: PathBuf,
    ctx: egui::Context,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub status: Status,
    pub busy: Option<String>,
    /// Result of the last operation: (ok, text).
    pub message: Option<(bool, String)>,
    pub commit_msg: String,
    pub remote_url: String,
    pub diff: Option<(PathBuf, String)>,
    pub available: bool,
    /// From Settings → Git; the app keeps it up to date.
    pub opts: GitSettings,
    /// Identity and remote, once `load_config` has read them.
    pub config: Option<RepoConfig>,
    /// Pull once the first status shows a repository with an upstream.
    pull_pending: bool,
}

pub fn run(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        // Never wait on an editor (rebase --continue, merge commits).
        .env("GIT_EDITOR", "true")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Couldn't run git: {e}"))?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    if out.status.success() {
        Ok(text(&out.stdout))
    } else {
        let err = text(&out.stderr);
        Err(if err.is_empty() { text(&out.stdout) } else { err })
    }
}

fn read_status(root: &Path) -> Status {
    let Ok(top) = run(root, &["rev-parse", "--show-toplevel"]) else {
        return Status::default();
    };
    let top = PathBuf::from(top);
    let mut s = Status { repo: true, ..Default::default() };
    if let Ok(dir) = run(root, &["rev-parse", "--absolute-git-dir"]) {
        let dir = PathBuf::from(dir);
        if dir.join("rebase-merge").exists() || dir.join("rebase-apply").exists() {
            s.op = Some(Op::Rebase);
        } else if dir.join("MERGE_HEAD").exists() {
            s.op = Some(Op::Merge);
        }
    }
    s.remote = run(root, &["remote"]).is_ok_and(|r| !r.is_empty());
    let raw = run(root, &["status", "--porcelain=v1", "-b", "-z", "--untracked-files=all", "--", "."])
        .unwrap_or_default();
    let mut fields = raw.split('\0').filter(|f| !f.is_empty());
    while let Some(f) = fields.next() {
        if let Some(b) = f.strip_prefix("## ") {
            parse_branch(b, &mut s);
            continue;
        }
        if f.len() < 4 {
            continue;
        }
        let (xy, path) = f.split_at(3);
        let xy = xy.as_bytes();
        let code = match (xy[0], xy[1]) {
            (b'?', _) => 'U',
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => 'C',
            (b'R', _) => {
                fields.next(); // original path
                'R'
            }
            (b' ', y) => y as char,
            (x, _) => x as char,
        };
        s.changes.push((top.join(path), code));
    }
    s
}

/// `main...origin/main [ahead 1, behind 2]`, `No commits yet on main`, `HEAD (no branch)`.
fn parse_branch(b: &str, s: &mut Status) {
    let b = b.strip_prefix("No commits yet on ").unwrap_or(b);
    let (head, rest) = b.split_once("...").map_or((b, ""), |(h, r)| (h, r));
    s.branch = head.split(' ').next().unwrap_or(head).to_string();
    s.upstream = !rest.is_empty();
    let num = |key: &str| {
        rest.split(key).nth(1).and_then(|t| t.trim_start().split([',', ']']).next()?.trim().parse().ok())
    };
    s.ahead = num("ahead").unwrap_or(0);
    s.behind = num("behind").unwrap_or(0);
}

impl Git {
    pub fn new(root: PathBuf, ctx: egui::Context, opts: GitSettings) -> Self {
        let (tx, rx) = channel();
        let available = Command::new("git").arg("--version").stdout(Stdio::null()).status().is_ok();
        let g = Git {
            root,
            ctx,
            tx,
            rx,
            status: Status::default(),
            busy: None,
            message: (!available).then(|| (false, "git isn't installed or not on PATH.".into())),
            commit_msg: String::new(),
            remote_url: String::new(),
            diff: None,
            available,
            pull_pending: opts.pull_on_open,
            opts,
            config: None,
        };
        g.refresh();
        g
    }

    fn spawn(&self, f: impl FnOnce(&Path, &Sender<Msg>) + Send + 'static) {
        if !self.available {
            return;
        }
        let (root, tx, ctx) = (self.root.clone(), self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            f(&root, &tx);
            ctx.request_repaint();
        });
    }

    pub fn refresh(&self) {
        self.spawn(|root, tx| {
            let _ = tx.send(Msg::Status(read_status(root)));
        });
    }

    /// Apply finished background work. Returns true if files on disk may have changed (pull).
    pub fn poll(&mut self) -> bool {
        let mut touched = false;
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Status(s) => {
                    self.status = s;
                    if std::mem::take(&mut self.pull_pending) && self.status.upstream && self.busy.is_none() {
                        self.pull();
                    }
                }
                Msg::Config(c) => self.config = Some(c),
                Msg::Done { what, result, touched_files } => {
                    self.busy = None;
                    touched |= touched_files;
                    self.message = Some(match result {
                        Ok(out) => (true, success_text(&what, &out)),
                        Err(e) if e.ends_with("Conflicts screen.") => (false, e),
                        Err(e) => (false, format!("{what} failed: {}", last_lines(&e))),
                    });
                    if what.starts_with("Commit") && self.message.as_ref().is_some_and(|m| m.0) {
                        self.commit_msg.clear();
                    }
                }
                Msg::Diff(p, d) => self.diff = Some((p, d)),
            }
        }
        touched
    }

    /// Run git commands in order, stopping at the first failure, then refresh status.
    fn job(&mut self, what: &str, steps: Vec<Vec<String>>, touches_files: bool) {
        if self.busy.is_some() || !self.available {
            return;
        }
        self.busy = Some(what.to_string());
        self.message = None;
        let what = what.to_string();
        self.spawn(move |root, tx| {
            let mut result = Ok(String::new());
            for step in &steps {
                let args: Vec<&str> = step.iter().map(String::as_str).collect();
                // Only commit when something is staged, so sync never fails on "nothing to commit".
                if args[0] == COMMIT_IF_STAGED {
                    if run(root, &["diff", "--cached", "--quiet"]).is_ok() {
                        continue;
                    }
                    result = run(root, &["commit", "-m", args[1]]);
                    if result.is_err() {
                        break;
                    }
                    continue;
                }
                result = run(root, &args);
                if result.is_err() {
                    if matches!(args[0], "pull" | "rebase" | "commit") {
                        let s = read_status(root);
                        let n = s.conflicts().count();
                        if s.op.is_some() && n > 0 {
                            // Stop here and let the user resolve it in the app.
                            let what = if args[0] == "pull" { "The pull" } else { "The next commit" };
                            result = Err(format!(
                                "{what} has conflicts in {n} {}. Resolve them on the Conflicts screen.",
                                if n == 1 { "file" } else { "files" }
                            ));
                        } else if args[0] == "pull" && s.op == Some(Op::Rebase) && run(root, &["rebase", "--abort"]).is_ok() {
                            // Failed for another reason: never leave the vault stuck mid-rebase.
                            result = result.map_err(|e| format!("{e}\nThe pull was undone; your notes are as before."));
                        }
                    }
                    break;
                }
            }
            let _ = tx.send(Msg::Done { what, result, touched_files: touches_files });
            let _ = tx.send(Msg::Status(read_status(root)));
        });
    }

    fn commit_steps(&self, msg: &str) -> Vec<Vec<String>> {
        let msg = if msg.trim().is_empty() {
            default_message(&self.opts.message, self.status.changes.len(), crate::compose::now())
        } else {
            msg.trim().into()
        };
        vec![
            vec!["add".into(), "-A".into(), "--".into(), ".".into()],
            vec![COMMIT_IF_STAGED.into(), msg],
        ]
    }

    fn push_steps(&self) -> Vec<String> {
        if self.status.upstream {
            vec!["push".into()]
        } else {
            vec!["push".into(), "-u".into(), "origin".into(), "HEAD".into()]
        }
    }

    fn pull_step(&self) -> Vec<String> {
        let how = if self.opts.rebase { "--rebase" } else { "--no-rebase" };
        vec!["pull".into(), how.into(), "--autostash".into()]
    }

    /// Normal commits and syncs wait until an interrupted pull is resolved.
    fn blocked(&mut self) -> bool {
        if self.status.op.is_some() {
            self.message = Some((false, "Resolve the conflicts from the last pull first.".into()));
        }
        self.status.op.is_some()
    }

    pub fn commit(&mut self) {
        if self.blocked() {
            return;
        }
        let mut steps = self.commit_steps(&self.commit_msg.clone());
        if self.opts.push_after_commit && self.status.remote {
            steps.push(self.push_steps());
            self.job("Commit and push", steps, false);
        } else {
            self.job("Commit", steps, false);
        }
    }

    pub fn pull(&mut self) {
        if self.blocked() {
            return;
        }
        let step = self.pull_step();
        self.job("Pull", vec![step], true);
    }

    pub fn push(&mut self) {
        if self.blocked() {
            return;
        }
        let steps = vec![self.push_steps()];
        self.job("Push", steps, false);
    }

    /// Commit everything (if anything changed), pull, then push.
    pub fn sync(&mut self) {
        if self.blocked() {
            return;
        }
        let mut steps = self.commit_steps(&self.commit_msg.clone());
        if self.status.remote {
            if self.status.upstream {
                steps.push(self.pull_step());
            }
            steps.push(self.push_steps());
        }
        self.job("Sync", steps, true);
    }

    pub fn init(&mut self) {
        self.job(
            "Initialize",
            vec![
                vec!["init".into()],
                vec!["add".into(), "-A".into(), "--".into(), ".".into()],
                vec!["commit".into(), "-m".into(), "Initial commit".into()],
            ],
            false,
        );
    }

    pub fn add_remote(&mut self) {
        let url = self.remote_url.trim().to_string();
        if !url.is_empty() {
            self.job("Add remote", vec![vec!["remote".into(), "add".into(), "origin".into(), url]], false);
            self.remote_url.clear();
        }
    }

    /// Stage a resolved file (`keep`) or delete it from both sides.
    pub fn resolve(&mut self, file: &Path, keep: bool) {
        let f = file.to_string_lossy().into_owned();
        let step = if keep { vec!["add".into(), "--".into(), f] } else { vec!["rm".into(), "-q".into(), "--".into(), f] };
        self.job("Resolve", vec![step], true);
    }

    /// Finish the interrupted pull once every conflict is resolved.
    pub fn continue_op(&mut self) {
        let step: Vec<String> = match self.status.op {
            Some(Op::Rebase) => vec!["rebase".into(), "--continue".into()],
            Some(Op::Merge) => vec!["commit".into(), "--no-edit".into()],
            None => return,
        };
        self.job("Continue", vec![step], true);
    }

    /// Give up on the pull and put everything back as it was before it.
    pub fn abort_op(&mut self) {
        let step: Vec<String> = match self.status.op {
            Some(Op::Rebase) => vec!["rebase".into(), "--abort".into()],
            Some(Op::Merge) => vec!["merge".into(), "--abort".into()],
            None => return,
        };
        self.job("Abort", vec![step], true);
    }

    /// Read the commit identity and remote, for Settings → Git.
    pub fn load_config(&self) {
        self.spawn(|root, tx| {
            let get = |args: &[&str]| run(root, args).unwrap_or_default();
            let c = RepoConfig {
                name: get(&["config", "user.name"]),
                email: get(&["config", "user.email"]),
                remote: get(&["remote", "get-url", "origin"]),
            };
            let _ = tx.send(Msg::Config(c));
        });
    }

    /// Save what changed between `old` and `new`: identity in this repository's own config,
    /// and the `origin` URL (added, changed or removed).
    pub fn save_config(&mut self, old: &RepoConfig, new: &RepoConfig) {
        let mut steps: Vec<Vec<String>> = Vec::new();
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<String>>();
        for (key, a, b) in [("user.name", &old.name, &new.name), ("user.email", &old.email, &new.email)] {
            if a.trim() != b.trim() {
                if b.trim().is_empty() {
                    steps.push(s(&["config", "--local", "--unset-all", key]));
                } else {
                    steps.push(s(&["config", "--local", key, b.trim()]));
                }
            }
        }
        let (a, b) = (old.remote.trim(), new.remote.trim());
        if a != b {
            steps.push(match (a.is_empty(), b.is_empty()) {
                (true, _) => s(&["remote", "add", "origin", b]),
                (false, true) => s(&["remote", "remove", "origin"]),
                (false, false) => s(&["remote", "set-url", "origin", b]),
            });
        }
        if !steps.is_empty() {
            self.config = Some(new.clone());
            self.job("Save settings", steps, false);
        }
    }

    pub fn load_diff(&self, file: &Path) {
        let file = file.to_path_buf();
        self.spawn(move |root, tx| {
            let f = file.to_string_lossy().into_owned();
            let tracked = run(root, &["ls-files", "--error-unmatch", "--", &f]).is_ok();
            let d = if tracked {
                run(root, &["diff", "HEAD", "--", &f]).unwrap_or_else(|e| e)
            } else {
                "New file: not committed yet.".into()
            };
            let _ = tx.send(Msg::Diff(file, d));
        });
    }
}

const COMMIT_IF_STAGED: &str = "\0commit-if-staged";

/// The commit message template with `{count}` ("3 files"), `{date}` and `{time}` filled in.
pub fn default_message(template: &str, n: usize, (date, time): (String, String)) -> String {
    let count = format!("{n} {}", if n == 1 { "file" } else { "files" });
    let msg = template.replace("{count}", &count).replace("{date}", &date).replace("{time}", &time);
    if msg.trim().is_empty() { format!("Update {count}") } else { msg.trim().to_string() }
}

fn success_text(what: &str, out: &str) -> String {
    let done = match what {
        "Commit" => "Committed.",
        "Commit and push" => "Committed and pushed.",
        "Save settings" => "Git settings saved.",
        "Pull" => "Pulled.",
        "Push" => "Pushed.",
        "Sync" => "Synced.",
        "Initialize" => "Repository created with an initial commit.",
        "Add remote" => "Remote added. Sync to push your notes.",
        "Resolve" => "Marked as resolved.",
        "Continue" => "Pull finished. Push or sync to share the merge.",
        "Abort" => "Pull undone; your notes are as before it.",
        _ => "Done.",
    };
    if out.contains("Already up to date") && what == "Pull" {
        return "Already up to date.".into();
    }
    match out.lines().find(|l| l.contains("changed")) {
        Some(stat) => format!("{done} {}", stat.trim()),
        None => done.into(),
    }
}

fn last_lines(s: &str) -> String {
    let lines: Vec<_> = s.lines().filter(|l| !l.starts_with("hint:")).collect();
    lines[lines.len().saturating_sub(4)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_in_messages() {
        let now = ("2026-12-21".to_string(), "09:30".to_string());
        assert_eq!(default_message("Update {count}", 1, now.clone()), "Update 1 file");
        assert_eq!(default_message("Notes {date} {time} ({count})", 3, now.clone()), "Notes 2026-12-21 09:30 (3 files)");
        assert_eq!(default_message("  ", 2, now), "Update 2 files");
    }

    #[test]
    fn parses_branch_line() {
        let mut s = Status::default();
        parse_branch("main...origin/main [ahead 2, behind 1]", &mut s);
        assert_eq!((s.branch.as_str(), s.upstream, s.ahead, s.behind), ("main", true, 2, 1));
        let mut s = Status::default();
        parse_branch("No commits yet on trunk", &mut s);
        assert_eq!((s.branch.as_str(), s.upstream), ("trunk", false));
    }

    #[test]
    fn reads_repo_status() {
        let dir = std::env::temp_dir().join(format!("fv-git-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        run(&dir, &["init", "-q"]).unwrap();
        std::fs::write(dir.join("a b.md"), "x").unwrap();
        let s = read_status(&dir);
        assert!(s.repo);
        assert_eq!(s.changes.len(), 1);
        assert_eq!(s.changes[0].1, 'U');
        assert!(s.changes[0].0.ends_with("a b.md"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
