//! Editing actions on the note text: wrap the selection in markers, change what kind of line
//! it is, and insert blocks picked from the `/` menu. Positions are char indices, as egui's
//! text cursor counts them. Each action returns the new text's selection (start, end).

/// Byte offset of char index `c` in `s` (clamped to the end).
fn byte(s: &str, c: usize) -> usize {
    s.char_indices().nth(c).map_or(s.len(), |(b, _)| b)
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

/// Something done to the selection, from the context menu or a shortcut.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Op {
    Wrap(&'static str, &'static str),
    /// Make the selected lines this kind of line (a prefix like `## `; "" = plain text).
    Line(&'static str),
    Link,
}

/// Wrap `a..b` in `pre`/`post`, or unwrap it if it is wrapped already. An empty selection
/// gets the markers with the cursor between them.
pub fn wrap(text: &mut String, (a, b): (usize, usize), pre: &str, post: &str) -> (usize, usize) {
    let (sa, sb) = (byte(text, a), byte(text, b));
    let (np, nq) = (chars(pre), chars(post));
    // Already wrapped: markers just outside the selection, or inside it.
    if text[..sa].ends_with(pre) && text[sb..].starts_with(post) {
        text.replace_range(sb..sb + post.len(), "");
        text.replace_range(sa - pre.len()..sa, "");
        return (a - np, b - np);
    }
    let inner = &text[sa..sb];
    if b - a >= np + nq && inner.starts_with(pre) && inner.ends_with(post) {
        let unwrapped = inner[pre.len()..inner.len() - post.len()].to_string();
        text.replace_range(sa..sb, &unwrapped);
        return (a, b - np - nq);
    }
    text.insert_str(sb, post);
    text.insert_str(sa, pre);
    (a + np, b + np)
}

/// `[selection](url)`, with `url` selected so it can be typed over.
pub fn link(text: &mut String, (a, b): (usize, usize)) -> (usize, usize) {
    let (sa, sb) = (byte(text, a), byte(text, b));
    let label = if a == b { "text".to_string() } else { text[sa..sb].to_string() };
    let n = chars(&label);
    text.replace_range(sa..sb, &format!("[{label}](url)"));
    if a == b { (a + 1, a + 1 + n) } else { (a + n + 3, a + n + 6) }
}

/// Line prefixes that [`set_line`] replaces: headings, lists, to-dos and quotes.
fn line_prefix(line: &str) -> usize {
    let t = line.trim_start();
    let indent = line.len() - t.len();
    let hashes = t.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
        return indent + hashes + 1;
    }
    for p in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ ", "> "] {
        if t.starts_with(p) {
            return indent + p.len();
        }
    }
    let d = t.bytes().take_while(u8::is_ascii_digit).count();
    if d > 0 && (t[d..].starts_with(". ") || t[d..].starts_with(") ")) {
        return indent + d + 2;
    }
    0
}

/// Give every line touched by `a..b` the prefix `p` (numbered lists count up), replacing the
/// prefix it had. Applying a line's own kind again turns it back into plain text.
pub fn set_line(text: &mut String, (a, b): (usize, usize), p: &str) -> (usize, usize) {
    let (sa, sb) = (byte(text, a), byte(text, b));
    let start = text[..sa].rfind('\n').map_or(0, |i| i + 1);
    let end = text[sb..].find('\n').map_or(text.len(), |i| sb + i);
    let original = text[start..end].to_string();
    let lines: Vec<&str> = original.split('\n').collect();
    let same = lines.iter().all(|l| {
        let n = line_prefix(l);
        let have = l[..n].trim_start();
        if p == "1. " { have.ends_with(". ") && have.as_bytes()[0].is_ascii_digit() } else { have == p }
    });
    let mut out = Vec::with_capacity(lines.len());
    for (i, l) in lines.iter().enumerate() {
        let n = line_prefix(l);
        let indent = &l[..l.len() - l.trim_start().len()];
        let indent = if n == 0 { "" } else { indent };
        let body = &l[n..];
        let new = if same || p.is_empty() {
            String::new()
        } else if p == "1. " {
            format!("{}. ", i + 1)
        } else {
            p.to_string()
        };
        out.push(format!("{indent}{new}{}", if n == 0 { *l } else { body }));
    }
    let joined = out.join("\n");
    let cursor_line_start = chars(&text[..start]);
    text.replace_range(start..end, &joined);
    if a == b && lines.len() == 1 {
        // Keep the caret at the same spot in the line's text.
        let old_prefix = chars(&lines[0][..line_prefix(lines[0])]);
        let new_prefix = chars(&out[0]) - chars(&lines[0][line_prefix(lines[0])..]);
        let c = cursor_line_start + new_prefix + (a - cursor_line_start).saturating_sub(old_prefix);
        return (c, c);
    }
    (cursor_line_start, cursor_line_start + chars(&joined))
}

pub fn apply(text: &mut String, sel: (usize, usize), op: Op) -> (usize, usize) {
    let sel = (sel.0.min(sel.1), sel.0.max(sel.1));
    match op {
        Op::Wrap(p, q) => wrap(text, sel, p, q),
        Op::Line(p) => set_line(text, sel, p),
        Op::Link => link(text, sel),
    }
}

// ---------------------------------------------------------------- the `/` menu

/// A block the `/` menu inserts. In `snippet`, `\u{1}` marks where the selection starts and
/// `\u{2}` where it ends (same place when missing). `{date}` and `{time}` are filled in.
pub struct Block {
    pub name: &'static str,
    /// Other words it is found by.
    pub words: &'static str,
    pub snippet: &'static str,
    /// Starts a line of its own.
    pub line: bool,
}

pub const BLOCKS: &[Block] = &[
    Block { name: "Heading 1", words: "h1 title", snippet: "# \u{1}", line: true },
    Block { name: "Heading 2", words: "h2", snippet: "## \u{1}", line: true },
    Block { name: "Heading 3", words: "h3", snippet: "### \u{1}", line: true },
    Block { name: "Bullet list", words: "ul unordered", snippet: "- \u{1}", line: true },
    Block { name: "Numbered list", words: "ol ordered", snippet: "1. \u{1}", line: true },
    Block { name: "To-do", words: "task checkbox", snippet: "- [ ] \u{1}", line: true },
    Block { name: "Quote", words: "blockquote", snippet: "> \u{1}", line: true },
    Block { name: "Callout", words: "note tip warning alert", snippet: "> [!NOTE]\n> \u{1}", line: true },
    Block { name: "Code block", words: "fence snippet", snippet: "```\u{1}\n\n```", line: true },
    Block { name: "Table", words: "grid", snippet: "| \u{1}Column\u{2} | Column |\n| --- | --- |\n|  |  |", line: true },
    Block { name: "Divider", words: "hr rule line separator", snippet: "---\n\u{1}", line: true },
    Block { name: "Link", words: "url", snippet: "[\u{1}text\u{2}](url)", line: false },
    Block { name: "Note link", words: "wikilink internal", snippet: "[[\u{1}]]", line: false },
    Block { name: "Image", words: "picture", snippet: "![\u{1}alt\u{2}](path)", line: false },
    Block { name: "Date", words: "today", snippet: "{date}\u{1}", line: false },
    Block { name: "Time", words: "now clock", snippet: "{time}\u{1}", line: false },
];

/// Blocks matching what was typed after `/`: names starting with it first.
pub fn matches(query: &str) -> Vec<&'static Block> {
    let q = query.trim().to_lowercase();
    let mut v: Vec<(u8, &Block)> = BLOCKS
        .iter()
        .filter_map(|b| {
            let name = b.name.to_lowercase();
            if name.starts_with(&q) {
                Some((0, b))
            } else if name.contains(&q) || b.words.split(' ').any(|w| w.starts_with(&q)) {
                Some((1, b))
            } else {
                None
            }
        })
        .collect();
    v.sort_by_key(|(rank, _)| *rank);
    v.into_iter().map(|(_, b)| b).collect()
}

/// The `/query` typed just before `cursor`, if the `/` began a word: (char index of `/`, query).
pub fn slash_query(text: &str, cursor: usize, slash: usize) -> Option<String> {
    if cursor <= slash {
        return None;
    }
    let (sa, sc) = (byte(text, slash), byte(text, cursor));
    let typed = text.get(sa..sc)?;
    let q = typed.strip_prefix('/')?;
    // A query is a few words; a newline or a second slash ends it.
    (!q.contains(['\n', '/']) && chars(q) <= 24).then(|| q.to_string())
}

/// Whether the `/` just typed at char `slash` starts a word (so it opens the menu).
pub fn opens_menu(text: &str, slash: usize) -> bool {
    let sa = byte(text, slash);
    text[sa..].starts_with('/') && text[..sa].chars().next_back().is_none_or(char::is_whitespace)
}

/// Replace `/query` (chars `from..to`) with `block`. Returns the new selection.
pub fn insert_block(text: &mut String, (from, to): (usize, usize), block: &Block, now: (String, String)) -> (usize, usize) {
    let (sa, sb) = (byte(text, from), byte(text, to));
    let mut snip = block.snippet.replace("{date}", &now.0).replace("{time}", &now.1);
    let line_start = text[..sa].ends_with('\n') || sa == 0;
    if block.line && !line_start {
        snip.insert(0, '\n');
    }
    let a = snip.find('\u{1}').unwrap_or(snip.len());
    let no_start = snip.replacen('\u{1}', "", 1);
    let b = no_start.find('\u{2}').unwrap_or(a);
    let clean = no_start.replace('\u{2}', "");
    let sel = (from + chars(&clean[..a]), from + chars(&clean[..b]));
    text.replace_range(sa..sb, &clean);
    sel
}

/// Local date and time now: ("2026-12-21", "14:05").
pub fn now() -> (String, String) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as libc::time_t;
    // SAFETY: localtime_r only writes the struct we hand it.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut tm);
        tm
    };
    (
        format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday),
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(t: &str, sel: (usize, usize), op: Op) -> (String, (usize, usize)) {
        let mut s = t.to_string();
        let r = apply(&mut s, sel, op);
        (s, r)
    }

    #[test]
    fn wraps_and_unwraps() {
        assert_eq!(run("a word b", (2, 6), Op::Wrap("**", "**")), ("a **word** b".into(), (4, 8)));
        assert_eq!(run("a **word** b", (4, 8), Op::Wrap("**", "**")), ("a word b".into(), (2, 6)));
        assert_eq!(run("a **word** b", (2, 10), Op::Wrap("**", "**")), ("a word b".into(), (2, 6)));
        assert_eq!(run("ü", (1, 1), Op::Wrap("`", "`")), ("ü``".into(), (2, 2)));
        assert_eq!(run("see this", (4, 8), Op::Link), ("see [this](url)".into(), (11, 14)));
    }

    #[test]
    fn changes_line_kinds() {
        assert_eq!(run("one\ntwo", (0, 5), Op::Line("- ")).0, "- one\n- two");
        assert_eq!(run("- one\n- two", (0, 9), Op::Line("1. ")).0, "1. one\n2. two");
        assert_eq!(run("## one", (3, 3), Op::Line("## ")), ("one".into(), (0, 0)));
        assert_eq!(run("# one", (4, 4), Op::Line("### ")), ("### one".into(), (6, 6)));
        assert_eq!(run("> q", (3, 3), Op::Line("")).0, "q");
    }

    #[test]
    fn slash_menu() {
        assert!(opens_menu("a /", 2));
        assert!(!opens_menu("a/b", 1));
        assert_eq!(slash_query("x /hea", 6, 2).as_deref(), Some("hea"));
        assert_eq!(slash_query("x /he\nz", 7, 2), None);
        assert_eq!(matches("h2")[0].name, "Heading 2");
        assert_eq!(matches("tab")[0].name, "Table");
        let mut t = "text /h".to_string();
        let sel = insert_block(&mut t, (5, 7), &BLOCKS[0], ("d".into(), "t".into()));
        assert_eq!((t.as_str(), sel), ("text \n# ", (8, 8)));
        let mut t = "/link".to_string();
        let link = BLOCKS.iter().find(|b| b.name == "Link").unwrap();
        let sel = insert_block(&mut t, (0, 5), link, ("d".into(), "t".into()));
        assert_eq!((t.as_str(), sel), ("[text](url)", (1, 5)));
        let mut t = "/d".to_string();
        let date = BLOCKS.iter().find(|b| b.name == "Date").unwrap();
        assert_eq!(insert_block(&mut t, (0, 2), date, ("2026-01-02".into(), "t".into())), (10, 10));
        assert_eq!(t, "2026-01-02");
    }
}
