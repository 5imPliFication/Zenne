//! Full-text search over the vault.
//!
//! An inverted index (term → postings) lives in memory; note text does not, so the
//! index stays a fraction of the vault's size. Terms sit in a `BTreeMap`, which makes
//! search-as-you-type prefix lookups a range scan. Queries are answered in well under
//! a millisecond on thousands of notes, so they run on the UI thread; only building the
//! index (reading every file) happens in the background, and afterwards it is kept up to
//! date incrementally: a save re-indexes one note, a rescan re-reads only files whose
//! modification time changed.
//!
//! Query language: words are ANDed; the last word matches as a prefix while typing;
//! `"exact phrase"`; `-word` excludes. Unknown words fall back to typo-tolerant matching.
//! Ranking is BM25 with boosts for hits in the note's name and headings.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::SystemTime;

const MAX_TERM: usize = 48;
const MAX_RESULTS: usize = 50;
/// Cap on how many index terms one prefix / fuzzy word may expand into.
const MAX_EXPAND: usize = 128;
const HEADING_WEIGHT: u16 = 3;
// BM25 parameters.
const K1: f32 = 1.2;
const B: f32 = 0.75;

#[derive(Clone, Copy)]
struct Posting {
    doc: u32,
    /// Weighted term frequency (heading hits count more).
    tf: u16,
    in_title: bool,
}

struct Doc {
    path: PathBuf,
    mtime: Option<SystemTime>,
    /// Token count, for BM25 length normalisation.
    len: u32,
    /// Distinct term ids, so the doc can be dropped from postings on change.
    terms: Vec<u32>,
}

type Expansion = Vec<(Box<str>, u32, f32)>;

/// Each distinct word is stored once: `terms` maps it to an id, postings are indexed by
/// id, and docs refer to terms by id. A posting is 8 bytes.
#[derive(Default)]
pub struct Index {
    docs: Vec<Option<Doc>>,
    free_docs: Vec<u32>,
    by_path: HashMap<PathBuf, u32>,
    terms: BTreeMap<Box<str>, u32>,
    postings: Vec<Vec<Posting>>,
    free_terms: Vec<u32>,
    /// Terms whose postings emptied; compacted away once they pile up.
    empty_terms: usize,
    total_len: u64,
    /// Typo expansions are the one costly lookup; earlier words of a query are
    /// re-expanded on every keystroke, so remember them until the index changes.
    typo_cache: RefCell<HashMap<(String, bool), Expansion>>,
}

// ---------------------------------------------------------------- tokenizing

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff)
}

/// Lowercased word tokens with their byte range in `text`. CJK characters are single
/// tokens, since those scripts don't separate words with spaces.
pub fn tokens(text: &str, mut f: impl FnMut(&str, usize, usize)) {
    let mut buf = String::new();
    let mut start = None;
    let flush = |buf: &mut String, start: &mut Option<usize>, end: usize, f: &mut dyn FnMut(&str, usize, usize)| {
        if let Some(s) = start.take() {
            if buf.len() <= MAX_TERM {
                f(buf, s, end);
            }
            buf.clear();
        }
    };
    for (i, c) in text.char_indices() {
        if is_cjk(c) {
            flush(&mut buf, &mut start, i, &mut f);
            buf.push(c);
            start = Some(i);
            flush(&mut buf, &mut start, i + c.len_utf8(), &mut f);
        } else if c.is_alphanumeric() || c == '_' {
            start.get_or_insert(i);
            buf.extend(c.to_lowercase());
        } else {
            flush(&mut buf, &mut start, i, &mut f);
        }
    }
    flush(&mut buf, &mut start, text.len(), &mut f);
}

fn token_list(s: &str) -> Vec<String> {
    let mut v = Vec::new();
    tokens(s, |t, _, _| v.push(t.to_string()));
    v
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

// ---------------------------------------------------------------- index maintenance

impl Index {
    pub fn len(&self) -> usize {
        self.by_path.len()
    }

    fn term_id(&mut self, tok: &str) -> u32 {
        if let Some(&id) = self.terms.get(tok) {
            return id;
        }
        let id = match self.free_terms.pop() {
            Some(id) => id,
            None => {
                self.postings.push(Vec::new());
                self.postings.len() as u32 - 1
            }
        };
        self.terms.insert(tok.into(), id);
        self.empty_terms += 1; // until its first posting lands
        id
    }

    /// (Re)index one note from its text.
    pub fn update(&mut self, path: &Path, text: &str) {
        self.remove(path);
        let mut counts: HashMap<u32, (u16, bool)> = HashMap::new();
        let mut len = 0u32;
        let mut in_fence = false;
        for line in text.lines() {
            let t = line.trim_start();
            if t.starts_with("```") {
                in_fence = !in_fence;
            }
            let w = if !in_fence && t.starts_with('#') { HEADING_WEIGHT } else { 1 };
            tokens(line, |tok, _, _| {
                len += 1;
                let id = self.term_id(tok);
                let c = counts.entry(id).or_insert((0, false));
                c.0 = c.0.saturating_add(w);
            });
        }
        let title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        tokens(&title, |tok, _, _| {
            let id = self.term_id(tok);
            counts.entry(id).or_insert((0, false)).1 = true;
        });

        let id = match self.free_docs.pop() {
            Some(id) => id,
            None => {
                self.docs.push(None);
                self.docs.len() as u32 - 1
            }
        };
        let mut terms = Vec::with_capacity(counts.len());
        for (term, (tf, in_title)) in counts {
            let list = &mut self.postings[term as usize];
            if list.is_empty() {
                self.empty_terms -= 1;
            }
            list.push(Posting { doc: id, tf, in_title });
            terms.push(term);
        }
        self.total_len += len as u64;
        self.docs[id as usize] = Some(Doc { path: path.to_path_buf(), mtime: mtime(path), len, terms });
        self.by_path.insert(path.to_path_buf(), id);
    }

    pub fn remove(&mut self, path: &Path) {
        self.typo_cache.get_mut().clear();
        let Some(id) = self.by_path.remove(path) else { return };
        let Some(doc) = self.docs[id as usize].take() else { return };
        for &t in &doc.terms {
            let list = &mut self.postings[t as usize];
            list.retain(|p| p.doc != id);
            if list.is_empty() {
                list.shrink_to_fit();
                self.empty_terms += 1;
            }
        }
        self.total_len -= doc.len as u64;
        self.free_docs.push(id);
        if self.empty_terms > 1024 && self.empty_terms * 4 > self.terms.len() {
            let (postings, free) = (&self.postings, &mut self.free_terms);
            self.terms.retain(|_, id| {
                let keep = !postings[*id as usize].is_empty();
                if !keep {
                    free.push(*id);
                }
                keep
            });
            self.empty_terms = 0;
        }
    }

    /// Bring the index in line with `notes`: drop vanished files, read new or modified ones.
    /// Unchanged files cost one `stat`.
    pub fn sync(&mut self, notes: &[PathBuf]) {
        let keep: HashSet<&PathBuf> = notes.iter().collect();
        let gone: Vec<PathBuf> = self.by_path.keys().filter(|p| !keep.contains(p)).cloned().collect();
        for p in gone {
            self.remove(&p);
        }
        for p in notes {
            let known = self.by_path.get(p).and_then(|&id| self.docs[id as usize].as_ref()).map(|d| d.mtime);
            let now = mtime(p);
            if known.is_some_and(|m| m.is_some() && m == now) {
                continue;
            }
            match std::fs::read_to_string(p) {
                Ok(text) => self.update(p, &text),
                Err(_) => self.remove(p),
            }
        }
    }
}

// ---------------------------------------------------------------- querying

#[derive(Default, Debug)]
struct Query {
    /// Each group must match; a group is one query word.
    words: Vec<(String, bool)>, // (word, prefix allowed)
    phrases: Vec<String>,
    exclude: Vec<String>,
}

fn parse(q: &str) -> Query {
    let mut out = Query::default();
    let trailing_space = q.ends_with(char::is_whitespace);
    let mut rest = q;
    let mut words = Vec::new();
    while !rest.is_empty() {
        rest = rest.trim_start();
        if let Some(r) = rest.strip_prefix('"') {
            let (phrase, after) = r.split_once('"').unwrap_or((r, ""));
            let toks = token_list(phrase);
            if !toks.is_empty() {
                out.phrases.push(toks.join(" "));
                words.extend(toks.into_iter().map(|t| (t, false)));
            }
            rest = after;
            continue;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (w, after) = rest.split_at(end);
        if let Some(neg) = w.strip_prefix('-').filter(|n| !n.is_empty()) {
            out.exclude.extend(token_list(neg));
        } else {
            words.extend(token_list(w).into_iter().map(|t| (t, true)));
        }
        rest = after;
    }
    // Only the word being typed matches as a prefix; finished words match whole
    // (with typo tolerance as a fallback).
    let n = words.len();
    for (i, (w, prefix)) in words.into_iter().enumerate() {
        let prefix = prefix && i + 1 == n && !trailing_space;
        if !out.words.iter().any(|(x, _)| *x == w) {
            out.words.push((w, prefix));
        }
    }
    out
}

/// Edit distance counting a swap of neighbouring letters as one edit (optimal string
/// alignment), with scratch buffers reused across calls so a scan over thousands of
/// terms allocates nothing.
#[derive(Default)]
struct Typo {
    a: Vec<char>,
    /// Which letters the word has, hashed to bits. Each edit can drop at most one of
    /// the word's letters, so a term missing more than `max` of them is skipped
    /// without running the distance table.
    mask: u64,
    b: Vec<char>,
    rows: [Vec<usize>; 3],
}

fn letters(cs: impl Iterator<Item = char>) -> u64 {
    cs.fold(0, |m, c| m | 1 << (c as u32 % 64))
}

impl Typo {
    fn new(word: &str) -> Self {
        Typo { a: word.chars().collect(), mask: letters(word.chars()), ..Default::default() }
    }

    /// (distance to the whole term, distance to the term's closest prefix), or None if
    /// both exceed `max`. Rows run over the query word, so the last row holds the
    /// distance to every prefix of the term at once.
    fn distance(&mut self, term: &str, max: usize, prefix: bool) -> Option<(usize, usize)> {
        let n = self.a.len();
        self.b.clear();
        // A prefix match never needs more than n + max letters of the term.
        let limit = if prefix { n + max } else { usize::MAX };
        self.b.extend(term.chars().take(limit.saturating_add(1)));
        if (self.mask & !letters(self.b.iter().copied().take(limit))).count_ones() as usize > max {
            return None;
        }
        if !prefix && self.b.len().abs_diff(n) > max || prefix && self.b.len() + max < n {
            return None;
        }
        let truncated = self.b.len() > limit;
        if truncated {
            self.b.truncate(limit);
        }
        let (a, b) = (&self.a, &self.b);
        let w = b.len() + 1;
        let [p2, p1, cur] = &mut self.rows;
        for r in [&mut *p2, &mut *p1, &mut *cur] {
            r.clear();
            r.resize(w, 0);
        }
        p1.iter_mut().enumerate().for_each(|(j, x)| *x = j);
        for i in 1..=n {
            cur[0] = i;
            let mut row_min = i;
            for j in 1..w {
                let cost = (a[i - 1] != b[j - 1]) as usize;
                let mut d = (p1[j] + 1).min(cur[j - 1] + 1).min(p1[j - 1] + cost);
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    d = d.min(p2[j - 2] + 1);
                }
                cur[j] = d;
                row_min = row_min.min(d);
            }
            if row_min > max {
                return None;
            }
            std::mem::swap(p2, p1);
            std::mem::swap(p1, cur);
        }
        let whole = if truncated { usize::MAX } else { p1[w - 1] };
        let best_prefix = if prefix { *p1.iter().min().unwrap() } else { usize::MAX };
        (whole <= max || best_prefix <= max).then_some((whole, best_prefix))
    }
}

pub struct Hit {
    pub path: PathBuf,
    /// Filled in for displayed hits: text around the first match.
    pub snippet: Option<Snippet>,
}

pub struct Snippet {
    pub text: String,
    /// Byte ranges in `text` to highlight.
    pub marks: Vec<(usize, usize)>,
    /// Char range of the first match in the note, for jumping the editor there.
    pub at: (usize, usize),
}

pub struct Results {
    pub hits: Vec<Hit>,
    /// Total notes that matched (hits is capped).
    pub total: usize,
    /// Index terms the query matched, for highlighting.
    matched: HashSet<Box<str>>,
    phrases: Vec<String>,
}

impl Index {
    /// Index terms a query word expands to, with a weight: exact 1.0, prefix less,
    /// typo matches least.
    fn expand(&self, word: &str, prefix: bool) -> Expansion {
        let live = |id: &u32| !self.postings[*id as usize].is_empty();
        let mut out: Expansion = Vec::new();
        if let Some((t, id)) = self.terms.get_key_value(word).filter(|(_, id)| live(id)) {
            out.push((t.clone(), *id, 1.0));
        }
        if prefix {
            let range = self.terms.range::<str, _>((Bound::Excluded(word), Bound::Unbounded));
            let completions = range.take_while(|(t, _)| t.starts_with(word)).filter(|(_, id)| live(id));
            for (t, id) in completions.take(MAX_EXPAND) {
                // Longer completions are weaker evidence of what was meant.
                let w = 0.85 * word.len() as f32 / t.len() as f32;
                out.push((t.clone(), *id, w.max(0.3)));
            }
        }
        let chars = word.chars().count();
        if !out.is_empty() || chars < 4 {
            return out;
        }
        let key = (word.to_string(), prefix);
        if let Some(hit) = self.typo_cache.borrow().get(&key) {
            return hit.clone();
        }
        // Typo tolerance. Only terms sharing the first letter are scanned (a BTreeMap
        // range), which keeps this fast and matches how people mistype.
        let max = if chars >= 8 { 2 } else { 1 };
        let first: String = word.chars().take(1).collect();
        let mut typo = Typo::new(word);
        let range = self.terms.range::<str, _>((Bound::Included(first.as_str()), Bound::Unbounded));
        for (t, id) in range.take_while(|(t, _)| t.starts_with(&first)).filter(|(_, id)| live(id)) {
            let Some((whole, pre)) = typo.distance(t, max, prefix) else { continue };
            let w = if whole <= max { 0.6 / (1 + whole) as f32 } else { 0.4 / (1 + pre) as f32 };
            out.push((t.clone(), *id, w));
            if out.len() >= MAX_EXPAND {
                break;
            }
        }
        self.typo_cache.borrow_mut().insert(key, out.clone());
        out
    }

    pub fn search(&self, q: &str) -> Results {
        let query = parse(q);
        let mut res = Results { hits: Vec::new(), total: 0, matched: HashSet::new(), phrases: query.phrases.clone() };
        if query.words.is_empty() {
            return res;
        }
        let n_docs = self.by_path.len().max(1) as f32;
        let avg_len = (self.total_len as f32 / n_docs).max(1.0);

        // Expand every word; the rarest one goes first so the candidate set starts small.
        let mut groups: Vec<_> = query.words.iter().map(|(w, p)| self.expand(w, *p)).collect();
        if groups.iter().any(Vec::is_empty) {
            return res;
        }
        groups.sort_by_key(|g| g.iter().map(|(_, id, _)| self.postings[*id as usize].len()).sum::<usize>());

        let n = self.docs.len();
        let mut score = vec![0f32; n];
        let mut hits = vec![0u16; n];
        let mut best = vec![0f32; n];
        let mut touched: Vec<u32> = Vec::new();
        for (gi, group) in groups.iter().enumerate() {
            let gi = gi as u16;
            touched.clear();
            for (term, id, weight) in group {
                let (postings, weight) = (&self.postings[*id as usize], *weight);
                res.matched.insert(term.clone());
                let idf = ((n_docs - postings.len() as f32 + 0.5) / (postings.len() as f32 + 0.5) + 1.0).ln();
                for p in postings {
                    let d = p.doc as usize;
                    if hits[d] != gi {
                        continue; // missed an earlier word
                    }
                    let len = self.docs[d].as_ref().map_or(1, |d| d.len) as f32;
                    let tf = p.tf as f32;
                    let mut s = idf * tf * (K1 + 1.0) / (tf + K1 * (1.0 - B + B * len / avg_len));
                    if p.in_title {
                        s += 2.0 * idf;
                    }
                    s *= weight;
                    if best[d] == 0.0 {
                        touched.push(p.doc);
                    }
                    best[d] = best[d].max(s);
                }
            }
            for &d in &touched {
                let d = d as usize;
                score[d] += best[d];
                best[d] = 0.0;
                hits[d] = gi + 1;
            }
            if touched.is_empty() {
                return res;
            }
        }
        let need = groups.len() as u16;
        for w in &query.exclude {
            if let Some(&id) = self.terms.get(w.as_str()) {
                self.postings[id as usize].iter().for_each(|p| hits[p.doc as usize] = 0);
            }
        }

        let mut found: Vec<(f32, u32)> =
            (0..n).filter(|&d| hits[d] == need).map(|d| (score[d], d as u32)).collect();

        // Phrases need the text itself: read only the candidates (already narrowed by
        // every phrase word being present).
        if !query.phrases.is_empty() {
            found.retain(|&(_, d)| {
                let Some(doc) = &self.docs[d as usize] else { return false };
                let Ok(text) = std::fs::read_to_string(&doc.path) else { return false };
                let joined = token_list(&text).join(" ");
                query.phrases.iter().all(|ph| contains_words(&joined, ph))
            });
        }

        res.total = found.len();
        let by_score = |a: &(f32, u32), b: &(f32, u32)| b.0.total_cmp(&a.0);
        if found.len() > MAX_RESULTS {
            found.select_nth_unstable_by(MAX_RESULTS, by_score);
            found.truncate(MAX_RESULTS);
        }
        found.sort_by(by_score);
        res.hits = found
            .into_iter()
            .filter_map(|(_, d)| {
                let doc = self.docs[d as usize].as_ref()?;
                Some(Hit { path: doc.path.clone(), snippet: None })
            })
            .collect();
        res
    }
}

/// Whole-word containment of space-joined token strings.
fn contains_words(hay: &str, needle: &str) -> bool {
    hay.match_indices(needle).any(|(i, _)| {
        let before = i == 0 || hay.as_bytes()[i - 1] == b' ';
        let end = i + needle.len();
        let after = end == hay.len() || hay.as_bytes()[end] == b' ';
        before && after
    })
}

impl Results {
    /// Load snippets for the first `n` hits that don't have one yet.
    pub fn fill_snippets(&mut self, n: usize) {
        for h in self.hits.iter_mut().take(n).filter(|h| h.snippet.is_none()) {
            let text = std::fs::read_to_string(&h.path).unwrap_or_default();
            h.snippet = Some(snippet(&text, &self.matched, &self.phrases));
        }
    }
}

const BEFORE: usize = 50;
const AFTER: usize = 160;

fn snippet(text: &str, matched: &HashSet<Box<str>>, phrases: &[String]) -> Snippet {
    let mut spans = Vec::new();
    tokens(text, |t, s, e| {
        if matched.contains(t) {
            spans.push((s, e));
        }
    });
    // Prefer the first spot where a phrase occurs, then the first heading/body hit.
    let mut first = spans.first().copied();
    if let Some(ph) = phrases.first() {
        let words: Vec<&str> = ph.split(' ').collect();
        let mut toks = Vec::new();
        tokens(text, |t, s, e| toks.push((t.to_string(), s, e)));
        if let Some(w) = toks.windows(words.len()).find(|w| w.iter().zip(&words).all(|(a, b)| a.0 == *b)) {
            first = Some((w[0].1, w[words.len() - 1].2));
        }
    }
    let Some((ms, me)) = first else {
        let end = floor_char(text, AFTER.min(text.len()));
        return Snippet { text: clean(&text[..end]), marks: vec![], at: (0, 0) };
    };
    // Window: start of the match's line (if close), else a bit before the match.
    let line_start = text[..ms].rfind('\n').map_or(0, |i| i + 1);
    let mut start = if ms - line_start <= BEFORE { line_start } else { floor_char(text, ms - BEFORE) };
    if start > line_start {
        // Begin on a word boundary.
        start = text[start..ms].find(' ').map_or(start, |i| start + i + 1);
    }
    let end = floor_char(text, (ms + AFTER).min(text.len()));
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    let mut marks = Vec::new();
    let mut cursor = start;
    for &(s, e) in spans.iter().filter(|(s, e)| *s >= start && *e <= end) {
        out.push_str(&clean(&text[cursor..s]));
        let a = out.len();
        out.push_str(&text[s..e]);
        marks.push((a, out.len()));
        cursor = e;
    }
    out.push_str(&clean(&text[cursor..end]));
    if end < text.len() {
        out.push('…');
    }
    let at = (text[..ms].chars().count(), text[..me].chars().count());
    Snippet { text: out, marks, at }
}

/// Collapse newlines and runs of whitespace so a snippet reads as one line, and drop
/// markdown heading markers (`##`).
fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    if s.starts_with(char::is_whitespace) {
        out.push(' ');
    }
    for w in s.split_whitespace().filter(|w| !w.bytes().all(|b| b == b'#')) {
        if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
        out.push_str(w);
    }
    if s.ends_with(char::is_whitespace) && !out.ends_with(' ') {
        out.push(' ');
    }
    out
}

fn floor_char(s: &str, mut i: usize) -> usize {
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

// ---------------------------------------------------------------- background owner

/// Owns the index and keeps it current; the index is moved to a worker thread while it
/// is being (re)built, so the UI never waits on disk.
pub struct Search {
    index: Option<Index>,
    rx: Option<Receiver<Index>>,
    /// Notes to sync against once the worker returns (changes arrived meanwhile).
    pending: Option<Vec<PathBuf>>,
    ctx: egui::Context,
}

impl Search {
    pub fn new(ctx: egui::Context) -> Self {
        Search { index: Some(Index::default()), rx: None, pending: None, ctx }
    }

    pub fn ready(&self) -> Option<&Index> {
        self.index.as_ref()
    }

    pub fn building(&self) -> bool {
        self.rx.is_some()
    }

    /// Re-sync with the note list in the background (reads only new/changed files).
    pub fn sync(&mut self, notes: Vec<PathBuf>) {
        let Some(mut index) = self.index.take() else {
            self.pending = Some(notes);
            return;
        };
        let (tx, rx) = channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            index.sync(&notes);
            let _ = tx.send(index);
            ctx.request_repaint();
        });
        self.rx = Some(rx);
    }

    /// The note was saved with `text`.
    pub fn update(&mut self, path: &Path, text: &str) {
        match &mut self.index {
            Some(i) => i.update(path, text),
            // The worker will see the new mtime only if it hasn't passed this file yet;
            // re-sync afterwards to be sure.
            None => {
                if self.pending.is_none() {
                    self.pending = Some(Vec::new());
                }
            }
        }
    }

    /// Returns true when a rebuilt index just arrived.
    pub fn poll(&mut self, notes: impl FnOnce() -> Vec<PathBuf>) -> bool {
        let Some(rx) = &self.rx else { return false };
        let Ok(index) = rx.try_recv() else { return false };
        self.index = Some(index);
        self.rx = None;
        if let Some(p) = self.pending.take() {
            let p = if p.is_empty() { notes() } else { p };
            self.sync(p);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(docs: &[(&str, &str)]) -> Index {
        let mut i = Index::default();
        for (name, text) in docs {
            i.update(Path::new(&format!("/v/{name}.md")), text);
        }
        i
    }

    fn names(r: &Results) -> Vec<String> {
        r.hits.iter().map(|h| h.path.file_stem().unwrap().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn tokenizes_unicode_and_cjk() {
        assert_eq!(token_list("Hello, Wörld! foo_bar 42"), ["hello", "wörld", "foo_bar", "42"]);
        assert_eq!(token_list("日本語 ok"), ["日", "本", "語", "ok"]);
    }

    #[test]
    fn and_prefix_title_ranking() {
        let i = index(&[
            ("Rust", "a systems language"),
            ("Cooking", "rust on a pan is bad; language of food"),
            ("Misc", "nothing here"),
        ]);
        assert_eq!(names(&i.search("rust")), ["Rust", "Cooking"]);
        assert_eq!(names(&i.search("rust lang")), ["Rust", "Cooking"]);
        assert_eq!(names(&i.search("rust food")), ["Cooking"]);
        assert!(i.search("rust nothing").hits.is_empty());
        assert_eq!(names(&i.search("rust -pan")), ["Rust"]);
    }

    #[test]
    fn typos_and_updates() {
        let mut i = index(&[("A", "the quick brown fox"), ("B", "slow turtle")]);
        assert_eq!(names(&i.search("quikc ")), ["A"]);
        assert_eq!(names(&i.search("turtel")), ["B"]);
        i.update(Path::new("/v/B.md"), "fast hare");
        assert!(i.search("turtle ").hits.is_empty());
        assert_eq!(names(&i.search("hare")), ["B"]);
        i.remove(Path::new("/v/A.md"));
        assert!(i.search("fox").hits.is_empty());
        assert!(i.expand("fox", false).is_empty());
    }

    #[test]
    fn parses_queries() {
        let q = parse("\"big cat\" -dog run");
        assert_eq!(q.phrases, ["big cat"]);
        assert_eq!(q.exclude, ["dog"]);
        assert_eq!(q.words, [("big".into(), false), ("cat".into(), false), ("run".into(), true)]);
        assert!(!parse("run ").words[0].1);
    }

    #[test]
    fn snippet_marks_matches() {
        let m: HashSet<Box<str>> = ["fox".into()].into_iter().collect();
        let s = snippet("# Title\n\nThe quick\nbrown fox jumps", &m, &[]);
        let marked: Vec<&str> = s.marks.iter().map(|&(a, b)| &s.text[a..b]).collect();
        assert_eq!(marked, ["fox"]);
        assert_eq!(s.at, (25, 28));
    }

    #[test]
    fn phrase_search_reads_files() {
        let dir = std::env::temp_dir().join(format!("fv-search-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.md"), dir.join("b.md"));
        std::fs::write(&a, "the big cat sat").unwrap();
        std::fs::write(&b, "cat is big").unwrap();
        let mut i = Index::default();
        i.sync(&[a.clone(), b.clone()]);
        assert_eq!(i.len(), 2);
        let r = i.search("\"big cat\"");
        assert_eq!(r.hits.len(), 1);
        assert_eq!(r.hits[0].path, a);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `cargo test --release bench -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench() {
        use std::time::Instant;
        // ~5000 notes of ~400 words drawn from a 30k-word vocabulary.
        let mut seed = 42u64;
        let mut rnd = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let vocab: Vec<String> = (0..30_000).map(|i| format!("w{}x{}", i, i * 7 % 13)).collect();
        let docs: Vec<String> = (0..5000)
            .map(|_| (0..400).map(|_| vocab[(rnd(30_000) * rnd(30_000) / 30_000) as usize].as_str()).collect::<Vec<_>>().join(" "))
            .collect();
        let t = Instant::now();
        let mut i = Index::default();
        for (n, d) in docs.iter().enumerate() {
            i.update(Path::new(&format!("/v/note{n}.md")), d);
        }
        println!("index 5000 notes ({} MB text): {:?}, {} terms", docs.iter().map(String::len).sum::<usize>() / 1_000_000, t.elapsed(), i.terms.len());
        for q in ["w1x1", "w1x1 w2x2", "w1", "w12x", "w1x1 w2x2 w3x3 w4x4", "w1234x3", "w1243x3 ", "zzzz"] {
            let t = Instant::now();
            i.search(q);
            let cold = t.elapsed();
            let t = Instant::now();
            let mut total = 0;
            for _ in 0..100 {
                total = i.search(q).total;
            }
            println!("{q:>22}: first {cold:>10.1?}, then {:>7.1} µs  ({total} hits)", t.elapsed().as_secs_f64() * 1e6 / 100.0);
        }
        let t = Instant::now();
        i.update(Path::new("/v/note7.md"), &docs[8]);
        println!("re-index one note: {:?}", t.elapsed());
    }
}
