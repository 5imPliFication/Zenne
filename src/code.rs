//! A small, fast code highlighter for fenced blocks (editor and preview), coloured from the
//! theme. One pass over the text, no grammars: keywords, strings, numbers, comments, calls,
//! and capitalised type names. Every byte of the input is kept, in order.

use crate::theme::th;
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Plain,
    Keyword,
    Str,
    Number,
    Func,
    Type,
    Comment,
    Punct,
}

fn color(k: Kind) -> Color32 {
    let p = th();
    match k {
        Kind::Plain => p.text,
        Kind::Keyword => p.keyword,
        Kind::Str => p.string,
        Kind::Number => p.number,
        Kind::Func => p.func,
        Kind::Type => p.type_,
        Kind::Comment => p.comment,
        Kind::Punct => p.secondary,
    }
}

/// Keywords of the usual languages, together: a word that is a keyword anywhere is
/// coloured everywhere. Cheap, and right far more often than not.
const KEYWORDS: &[&str] = &[
    "abstract", "and", "as", "async", "await", "break", "case", "catch", "class", "const", "continue",
    "def", "default", "defer", "del", "do", "elif", "else", "enum", "except", "export", "extends",
    "extern", "final", "finally", "fn", "for", "foreach", "from", "func", "function", "go", "goto",
    "if", "impl", "implements", "import", "in", "include", "interface", "is", "lambda", "let", "local",
    "loop", "match", "mod", "module", "move", "mut", "namespace", "new", "not", "or", "package", "pass",
    "private", "protected", "pub", "public", "raise", "ref", "return", "select", "self", "Self", "static",
    "struct", "super", "switch", "this", "throw", "throws", "trait", "try", "type", "typeof", "unsafe",
    "use", "using", "var", "void", "where", "while", "with", "yield", "then", "end", "fi", "done", "esac",
    "elseif", "unless", "until", "begin", "rescue", "ensure", "val", "object", "override", "virtual",
    "echo", "export", "readonly", "sizeof", "typedef", "union", "volatile", "register", "inline",
];

/// Constants, shown in the number colour.
const CONSTANTS: &[&str] = &["true", "false", "null", "nil", "None", "True", "False", "undefined", "NaN"];

/// Keywords for languages written in capitals (matched case-insensitively there).
const SQL: &[&str] = &[
    "select", "from", "where", "and", "or", "not", "insert", "into", "values", "update", "set", "delete",
    "create", "table", "drop", "alter", "join", "left", "right", "inner", "outer", "on", "group", "by",
    "order", "having", "limit", "as", "distinct", "union", "all", "null", "is", "in", "like", "primary",
    "key", "index", "view", "case", "when", "then", "else", "end", "asc", "desc", "with", "exists",
];

struct Lang {
    line: &'static [&'static str],
    block: bool,
    sql: bool,
}

fn lang(name: &str) -> Lang {
    let n = name.trim().to_ascii_lowercase();
    let n = n.split([' ', ',', '{']).next().unwrap_or("");
    let hash = matches!(
        n,
        "py" | "python" | "sh" | "bash" | "zsh" | "fish" | "shell" | "console" | "rb" | "ruby" | "yaml"
            | "yml" | "toml" | "r" | "perl" | "pl" | "ps1" | "powershell" | "nix" | "make" | "makefile"
            | "dockerfile" | "ini" | "conf" | "cmake" | "elixir" | "ex" | "julia" | "jl" | "nim" | "tcl"
    );
    let dash = matches!(n, "sql" | "lua" | "haskell" | "hs" | "elm" | "ada" | "vhdl");
    let sql = n == "sql";
    match () {
        _ if hash => Lang { line: &["#"], block: false, sql },
        _ if dash => Lang { line: &["--"], block: n == "sql", sql },
        _ if matches!(n, "html" | "xml" | "svg" | "md" | "markdown" | "json" | "txt" | "text") => {
            Lang { line: &[], block: false, sql }
        }
        _ if matches!(n, "css" | "scss" | "less") => Lang { line: &["//"], block: true, sql },
        // C-like, and anything unknown.
        _ => Lang { line: &["//"], block: true, sql },
    }
}

fn tokens(code: &str, lang_name: &str) -> Vec<(usize, usize, Kind)> {
    let l = lang(lang_name);
    let b = code.as_bytes();
    let mut out: Vec<(usize, usize, Kind)> = Vec::new();
    let mut push = |s: usize, e: usize, k: Kind| {
        if let Some(last) = out.last_mut()
            && last.2 == k
            && last.1 == s
        {
            last.1 = e;
        } else {
            out.push((s, e, k));
        }
    };
    let line_end = |i: usize| code[i..].find('\n').map_or(code.len(), |n| i + n);
    let mut i = 0;
    while i < b.len() {
        let rest = &code[i..];
        let c = b[i];
        // Comments.
        if l.line.iter().any(|m| rest.starts_with(m))
            && (!rest.starts_with('#') || i == 0 || b[i - 1].is_ascii_whitespace())
        {
            let e = line_end(i);
            push(i, e, Kind::Comment);
            i = e;
            continue;
        }
        if l.block && rest.starts_with("/*") {
            let e = rest[2..].find("*/").map_or(code.len(), |n| i + n + 4);
            push(i, e, Kind::Comment);
            i = e;
            continue;
        }
        // Strings: triple quotes may span lines; others stop at the line's end.
        if matches!(c, b'"' | b'\'' | b'`') {
            let q = c as char;
            let triple: String = std::iter::repeat_n(q, 3).collect();
            if rest.starts_with(&triple) {
                let e = rest[3..].find(&triple).map_or(code.len(), |n| i + n + 6);
                push(i, e, Kind::Str);
                i = e;
                continue;
            }
            let stop = if c == b'`' { code.len() } else { line_end(i) };
            let mut j = i + 1;
            let mut closed = false;
            while j < stop {
                match b[j] {
                    b'\\' => j += 2,
                    x if x == c => {
                        closed = true;
                        j += 1;
                        break;
                    }
                    _ => j += 1,
                }
            }
            if closed {
                push(i, j.min(code.len()), Kind::Str);
                i = j.min(code.len());
            } else {
                // A lone quote (a Rust lifetime, an apostrophe): not a string.
                push(i, i + 1, Kind::Punct);
                i += 1;
            }
            continue;
        }
        if c.is_ascii_digit() {
            let n = rest.find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '.' || ch == '_')).unwrap_or(rest.len());
            push(i, i + n, Kind::Number);
            i += n;
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 {
            let n = rest
                .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                .unwrap_or(rest.len());
            let n = n.max(rest.chars().next().map_or(1, char::len_utf8));
            let w = &rest[..n];
            let next = rest[n..].trim_start_matches([' ', '\t']).as_bytes().first().copied();
            let kind = if CONSTANTS.contains(&w) {
                Kind::Number
            } else if if l.sql { SQL.contains(&w.to_ascii_lowercase().as_str()) } else { KEYWORDS.contains(&w) } {
                Kind::Keyword
            } else if next == Some(b'(') || rest[n..].starts_with("!(") {
                Kind::Func
            } else if w.chars().next().is_some_and(char::is_uppercase) {
                Kind::Type
            } else {
                Kind::Plain
            };
            push(i, i + n, kind);
            i += n;
            continue;
        }
        let n = rest.chars().next().map_or(1, char::len_utf8);
        push(i, i + n, if c.is_ascii_whitespace() { Kind::Plain } else { Kind::Punct });
        i += n;
    }
    out
}

/// Append `code` to `job`, coloured, using `base` for everything but the colour.
pub fn append(job: &mut LayoutJob, code: &str, lang: &str, base: &TextFormat) {
    for (s, e, k) in tokens(code, lang) {
        let mut f = base.clone();
        f.color = color(k);
        f.italics = k == Kind::Comment;
        job.append(&code[s..e], 0.0, f);
    }
}

/// A whole highlighted block, for the preview.
pub fn highlight(code: &str, lang: &str, font: FontId) -> LayoutJob {
    let mut job = LayoutJob::default();
    append(&mut job, code, lang, &TextFormat::simple(font, th().text));
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(code: &str, lang: &str) -> Vec<(&'static str, String)> {
        tokens(code, lang)
            .into_iter()
            .filter(|t| t.2 != Kind::Plain && t.2 != Kind::Punct)
            .map(|(s, e, k)| (format!("{k:?}").leak() as &str, code[s..e].to_string()))
            .collect()
    }

    #[test]
    fn covers_every_byte() {
        for (code, lang) in [
            ("fn main() { let x = \"hi\\\"\"; // c\n}", "rust"),
            ("def f(a): # c\n  return 'x' + \"\"\"y\nz\"\"\"", "python"),
            ("SELECT * FROM t -- c", "sql"),
            ("ünï 'a lone 'quote", ""),
            ("/* never closed", "c"),
            ("\"never closed", "js"),
        ] {
            let t = tokens(code, lang);
            let mut at = 0;
            for (s, e, _) in &t {
                assert_eq!(*s, at, "{code}");
                at = *e;
            }
            assert_eq!(at, code.len(), "{code}");
        }
    }

    #[test]
    fn colours_the_usual_things() {
        let k = kinds("fn add(a: i32) -> Option<u8> { return 42; } // done", "rust");
        assert!(k.contains(&("Keyword", "fn".into())));
        assert!(k.contains(&("Func", "add".into())));
        assert!(k.contains(&("Type", "Option".into())));
        assert!(k.contains(&("Number", "42".into())));
        assert!(k.contains(&("Comment", "// done".into())));
        let k = kinds("x = 'hi'  # note", "py");
        assert!(k.contains(&("Str", "'hi'".into())));
        assert!(k.contains(&("Comment", "# note".into())));
        assert!(kinds("select a from b", "sql").contains(&("Keyword", "select".into())));
    }
}
