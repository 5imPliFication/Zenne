//! Markdown source highlighting for the editor. Every source character is kept
//! (markers are only dimmed) so cursor positions map 1:1 to the text.

use crate::theme::*;
use egui::text::{LayoutJob, TextFormat};
use crate::fonts::{editor, editor_bold};
use egui::{Color32, FontFamily, FontId, Stroke};
use std::hash::{Hash, Hasher};

#[derive(Default)]
pub struct Highlighter {
    key: u64,
    job: LayoutJob,
}

impl Highlighter {
    pub fn job(&mut self, text: &str, base: f32) -> LayoutJob {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut h);
        base.to_bits().hash(&mut h);
        // A theme change recolours everything, even when the text is the same.
        generation().hash(&mut h);
        let key = h.finish();
        if key != self.key || self.job.sections.is_empty() {
            self.key = key;
            self.job = highlight(text, base);
        }
        self.job.clone()
    }
}

fn fmt(size: f32, color: Color32) -> TextFormat {
    with_family(size, color, editor())
}

fn bold(size: f32, color: Color32) -> TextFormat {
    with_family(size, color, editor_bold())
}

fn with_family(size: f32, color: Color32, family: FontFamily) -> TextFormat {
    TextFormat {
        font_id: FontId::new(size, family),
        color,
        line_height: Some((size * 1.55).round()),
        ..Default::default()
    }
}

fn mono(size: f32, color: Color32) -> TextFormat {
    TextFormat {
        font_id: FontId::monospace(size * 0.9),
        color,
        line_height: Some((size * 1.55).round()),
        ..Default::default()
    }
}

pub fn highlight(text: &str, base: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    // Inside a fence: its language and where its body starts. The body is highlighted
    // in one piece when the fence closes, so block comments and strings can span lines.
    let mut fence: Option<(&str, usize)> = None;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if let Some(info) = trimmed.strip_prefix("```") {
            match fence.take() {
                Some((lang, body)) => crate::code::append(&mut job, &text[body..start], lang, &mono(base, th().text)),
                None => fence = Some((info.trim(), at)),
            }
            job.append(line, 0.0, mono(base, th().muted));
            continue;
        }
        if fence.is_some() {
            continue;
        }

        let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            let size = (base * [1.7, 1.45, 1.25, 1.12, 1.05, 1.0][hashes - 1]).round();
            let m = indent + hashes + 1;
            job.append(&line[..m], 0.0, fmt(size, th().muted));
            let color = [th().h1, th().h2, th().h3][(hashes - 1).min(2)];
            inline(&mut job, &line[m..], size, color, true);
            continue;
        }
        if trimmed.starts_with('>') {
            let m = indent + 1;
            job.append(&line[..m], 0.0, fmt(base, th().accent));
            let mut f = fmt(base, th().quote);
            f.italics = true;
            job.append(&line[m..], 0.0, f);
            continue;
        }
        if matches!(trimmed.trim_end(), "---" | "***" | "___") {
            job.append(line, 0.0, fmt(base, th().muted));
            continue;
        }
        if let Some(m) = list_marker(trimmed) {
            let m = indent + m;
            job.append(&line[..m], 0.0, fmt(base, th().accent));
            let rest = &line[m..];
            if rest.starts_with("[x] ") || rest.starts_with("[X] ") {
                job.append(&rest[..4], 0.0, fmt(base, th().accent));
                let mut f = fmt(base, th().muted);
                f.strikethrough = Stroke::new(1.0, th().muted);
                job.append(&rest[4..], 0.0, f);
            } else if rest.starts_with("[ ] ") {
                job.append(&rest[..4], 0.0, fmt(base, th().accent));
                inline(&mut job, &rest[4..], base, th().text, false);
            } else {
                inline(&mut job, rest, base, th().text, false);
            }
            continue;
        }
        inline(&mut job, line, base, th().text, false);
    }
    if let Some((lang, body)) = fence {
        crate::code::append(&mut job, &text[body..], lang, &mono(base, th().text));
    }
    job
}

/// Length of a list marker (`- `, `* `, `+ `, `12. `) at the start of `s`.
fn list_marker(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.len() >= 2 && matches!(b[0], b'-' | b'*' | b'+') && b[1] == b' ' {
        return Some(2);
    }
    let d = b.iter().take_while(|c| c.is_ascii_digit()).count();
    (d > 0 && b.len() > d + 1 && matches!(b[d], b'.' | b')') && b[d + 1] == b' ').then_some(d + 2)
}

#[derive(Clone, Copy)]
enum Tok {
    Wiki,
    Code,
    Bold,
    Italic,
    Link,
    Tag,
}

fn inline(job: &mut LayoutJob, s: &str, size: f32, color: Color32, strong: bool) {
    let plain_fmt = || if strong { bold(size, color) } else { fmt(size, color) };
    let b = s.as_bytes();
    let (mut i, mut plain) = (0, 0);
    while i < b.len() {
        let rest = &s[i..];
        let prev_space = i == 0 || b[i - 1].is_ascii_whitespace();
        let tok = if rest.starts_with("[[") {
            rest[2..].find("]]").map(|e| (e + 4, Tok::Wiki))
        } else if b[i] == b'`' {
            rest[1..].find('`').map(|e| (e + 2, Tok::Code))
        } else if rest.starts_with("**") || rest.starts_with("__") {
            rest[2..].find(&rest[..2]).filter(|e| *e > 0).map(|e| (e + 4, Tok::Bold))
        } else if (b[i] == b'*' || b[i] == b'_')
            && prev_space
            && b.get(i + 1).is_some_and(|c| !c.is_ascii_whitespace())
        {
            rest[1..].find(b[i] as char).filter(|e| *e > 0).map(|e| (e + 2, Tok::Italic))
        } else if b[i] == b'[' {
            rest.find("](").and_then(|m| rest[m..].find(')').map(|e| (m + e + 1, Tok::Link)))
        } else if b[i] == b'#' && prev_space && b.get(i + 1).is_some_and(|c| c.is_ascii_alphanumeric()) {
            let n = rest[1..]
                .find(|c: char| !(c.is_alphanumeric() || "-_/".contains(c)))
                .unwrap_or(rest.len() - 1);
            Some((n + 1, Tok::Tag))
        } else {
            None
        };

        let Some((len, kind)) = tok else {
            i += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        if plain < i {
            job.append(&s[plain..i], 0.0, plain_fmt());
        }
        let t = &s[i..i + len];
        let dim = fmt(size, th().muted);
        match kind {
            Tok::Wiki => {
                job.append(&t[..2], 0.0, dim.clone());
                let mut f = fmt(size, th().accent_text);
                f.underline = Stroke::new(1.0, th().accent.gamma_multiply(0.4));
                job.append(&t[2..len - 2], 0.0, f);
                job.append(&t[len - 2..], 0.0, dim);
            }
            Tok::Code => {
                let mut f = mono(size, th().code);
                f.background = th().raised;
                job.append(t, 0.0, f);
            }
            Tok::Bold => {
                job.append(&t[..2], 0.0, dim.clone());
                // Bold inside a heading keeps the heading's colour.
                job.append(&t[2..len - 2], 0.0, bold(size, if strong { color } else { th().bold }));
                job.append(&t[len - 2..], 0.0, dim);
            }
            Tok::Italic => {
                let mut f = fmt(size, if strong { color } else { th().italic });
                f.italics = true;
                job.append(&t[..1], 0.0, dim.clone());
                job.append(&t[1..len - 1], 0.0, f);
                job.append(&t[len - 1..], 0.0, dim);
            }
            Tok::Link => {
                let m = t.find("](").unwrap();
                job.append(&t[..1], 0.0, dim.clone());
                job.append(&t[1..m], 0.0, fmt(size, th().accent_text));
                job.append(&t[m..], 0.0, dim);
            }
            Tok::Tag => job.append(t, 0.0, fmt(size, th().accent)),
        }
        i += len;
        plain = i;
    }
    if plain < b.len() {
        job.append(&s[plain..], 0.0, plain_fmt());
    }
}

/// Wikilink target at a byte offset in `text`, if the offset is inside `[[...]]`.
pub fn wikilink_at(text: &str, byte: usize) -> Option<String> {
    let start = text[..byte].rfind('\n').map_or(0, |i| i + 1);
    let end = text[byte..].find('\n').map_or(text.len(), |i| byte + i);
    let line = &text[start..end];
    crate::vault::wikilink_spans(line)
        .into_iter()
        .find(|(s, e)| (start + s..start + e).contains(&byte))
        .map(|(s, e)| crate::vault::link_target(&line[s + 2..e - 2]))
}

/// Turn `[[Target|alias]]` into `[alias](<vault:Target>)` for the preview.
pub fn preview_source(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let mut in_fence = false;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        if in_fence {
            out.push_str(line);
            continue;
        }
        let mut last = 0;
        for (s, e) in crate::vault::wikilink_spans(line) {
            out.push_str(&line[last..s]);
            let inner = &line[s + 2..e - 2];
            let target = crate::vault::link_target(inner);
            let label = inner.split_once('|').map_or(inner, |(_, a)| a).trim();
            out.push_str(&format!("[{label}](<vault:{target}>)"));
            last = e;
        }
        out.push_str(&line[last..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_every_char() {
        let t = "# Title **b** *i* `c` [[L|a]] [x](y) #tag\n- [x] done\n> q\n```rust\nfn x() {} /* a\nb */\n```\nünï *x\n```\nopen";
        let job = highlight(t, 15.0);
        assert_eq!(job.text, t);
    }

    #[test]
    fn finds_link_under_cursor() {
        let t = "a\nsee [[Foo#bar|x]] ok";
        assert_eq!(wikilink_at(t, 9).as_deref(), Some("Foo"));
        assert_eq!(wikilink_at(t, 2), None);
    }

    #[test]
    fn preview_rewrites_links() {
        assert_eq!(preview_source("[[A b|c]]"), "[c](<vault:A b>)");
    }
}
