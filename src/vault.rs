//! Vault on disk: folder tree, note index and [[wikilink]] parsing.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub children: Vec<Entry>,
}

pub struct Vault {
    pub root: PathBuf,
    pub tree: Entry,
    /// Outgoing link targets (raw names) per note.
    pub links: HashMap<PathBuf, Vec<String>>,
    /// Other file extensions shown in the tree because a plugin can open them.
    pub extra: Vec<String>,
}

impl Vault {
    pub fn open(root: PathBuf) -> std::io::Result<Self> {
        fs::create_dir_all(&root)?;
        let root = root.canonicalize()?;
        let mut v = Vault {
            tree: scan(&root, &[]),
            root,
            links: HashMap::new(),
            extra: Vec::new(),
        };
        v.reindex();
        Ok(v)
    }

    pub fn rescan(&mut self) {
        self.tree = scan(&self.root, &self.extra);
        self.reindex();
    }

    /// Show files with these extensions too (plugin file types). Rescans if they changed.
    pub fn set_extra(&mut self, exts: Vec<String>) {
        if exts != self.extra {
            self.extra = exts;
            self.tree = scan(&self.root, &self.extra);
        }
    }

    /// Find any vault file by name (`report.pdf`) or vault-relative path.
    pub fn find_file(&self, name: &str) -> Option<PathBuf> {
        let direct = self.root.join(name);
        if direct.is_file() {
            return Some(direct);
        }
        fn find(e: &Entry, name: &str) -> Option<PathBuf> {
            e.children.iter().find_map(|c| if c.is_dir { find(c, name) } else { (c.name.eq_ignore_ascii_case(name)).then(|| c.path.clone()) })
        }
        find(&self.tree, name)
    }

    fn reindex(&mut self) {
        let mut notes = Vec::new();
        collect_notes(&self.tree, &mut notes);
        self.links = notes
            .into_iter()
            .map(|p| {
                let l = fs::read_to_string(&p).map(|t| extract_links(&t)).unwrap_or_default();
                (p, l)
            })
            .collect();
    }

    pub fn update_links(&mut self, path: &Path, text: &str) {
        self.links.insert(path.to_path_buf(), extract_links(text));
    }

    /// Find a note by wikilink name: exact relative path first, then file stem.
    pub fn resolve(&self, name: &str) -> Option<PathBuf> {
        let name = name.trim().trim_end_matches(".md");
        let lower = name.to_lowercase();
        let mut by_stem = None;
        for p in self.links.keys() {
            let rel = p.strip_prefix(&self.root).unwrap_or(p).with_extension("");
            if rel.to_string_lossy().to_lowercase() == lower {
                return Some(p.clone());
            }
            if by_stem.is_none() && note_name(p).to_lowercase() == lower {
                by_stem = Some(p.clone());
            }
        }
        by_stem
    }

    /// Rewrite `[[old...]]` to `[[new...]]` in every note. Returns the files changed.
    pub fn rename_links(&self, old: &str, new: &str) -> Vec<PathBuf> {
        let old_l = old.to_lowercase();
        let mut changed = Vec::new();
        for p in self.links.keys() {
            let Ok(text) = fs::read_to_string(p) else { continue };
            let mut out = String::with_capacity(text.len());
            let mut last = 0;
            for (s, e) in wikilink_spans(&text) {
                let inner = &text[s + 2..e - 2];
                let t = link_target(inner);
                if t.to_lowercase() == old_l {
                    let start = s + 2 + inner.find(t.as_str()).unwrap_or(0);
                    out.push_str(&text[last..start]);
                    out.push_str(new);
                    last = start + t.len();
                }
            }
            if last > 0 {
                out.push_str(&text[last..]);
                if fs::write(p, &out).is_ok() {
                    changed.push(p.clone());
                }
            }
        }
        changed
    }

    pub fn notes_sorted(&self) -> Vec<PathBuf> {
        let mut v: Vec<_> = self.links.keys().cloned().collect();
        v.sort();
        v
    }
}

pub fn note_name(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn is_note(p: &Path) -> bool {
    p.extension().is_some_and(|x| x == "md")
}

fn scan(dir: &Path, extra: &[String]) -> Entry {
    let mut children: Vec<Entry> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            if path.is_dir() {
                Some(scan(&path, extra))
            } else if is_note(&path)
                || path.extension().is_some_and(|x| extra.iter().any(|e| x.eq_ignore_ascii_case(e)))
            {
                Some(Entry { name, path, is_dir: false, children: vec![] })
            } else {
                None
            }
        })
        .collect();
    children.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Entry {
        name: dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        path: dir.to_path_buf(),
        is_dir: true,
        children,
    }
}

fn collect_notes(e: &Entry, out: &mut Vec<PathBuf>) {
    if e.is_dir {
        e.children.iter().for_each(|c| collect_notes(c, out));
    } else if is_note(&e.path) {
        out.push(e.path.clone());
    }
}

/// `[[Target#heading|alias]]` → `Target`. Skips links inside code fences.
pub fn extract_links(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        for (s, e) in wikilink_spans(line) {
            let target = link_target(&line[s + 2..e - 2]);
            if !target.is_empty() && !out.contains(&target) {
                out.push(target);
            }
        }
    }
    out
}

pub fn link_target(inner: &str) -> String {
    inner.split(['|', '#']).next().unwrap_or("").trim().to_string()
}

/// Byte spans (start, end) of every `[[...]]` in `s`, brackets included.
pub fn wikilink_spans(s: &str) -> Vec<(usize, usize)> {
    let mut v = Vec::new();
    let mut i = 0;
    while let Some(a) = s[i..].find("[[") {
        let start = i + a;
        match s[start + 2..].find("]]") {
            Some(b) if !s[start + 2..start + 2 + b].contains('\n') => {
                let end = start + 2 + b + 2;
                v.push((start, end));
                i = end;
            }
            _ => break,
        }
    }
    v
}

/// Make a name safe to use as a file name.
pub fn sanitize(name: &str) -> String {
    name.trim()
        .chars()
        .map(|c| if "/\\:*?\"<>|".contains(c) { '-' } else { c })
        .collect()
}

pub fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let make = |n: usize| {
        let s = if n == 0 { stem.to_string() } else { format!("{stem} {n}") };
        dir.join(if ext.is_empty() { s } else { format!("{s}.{ext}") })
    };
    (0..).map(make).find(|p| !p.exists()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_links() {
        let t = "see [[A]] and [[B#h|alias]]\n```\n[[C]]\n```\n[[A]]";
        assert_eq!(extract_links(t), vec!["A", "B"]);
    }
}
