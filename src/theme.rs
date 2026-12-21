//! Themes: a palette of named colours, applied at runtime.
//!
//! Built-in: Graphite (default), Dark, Light. User themes are `.theme` files in
//! `~/.config/zenne/themes/`: plain `key = value` lines, easy to edit and share.

use egui::{Color32, CornerRadius, Shadow, Stroke};
use std::cell::Cell;
use std::fs;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Palette {
    pub dark: bool,
    /// Window background, editor.
    pub bg: Color32,
    /// Sidebars, dialogs.
    pub panel: Color32,
    /// Inputs, raised surfaces.
    pub raised: Color32,
    /// Strong borders, disabled icons.
    pub strong: Color32,
    /// Tertiary text, hints.
    pub muted: Color32,
    /// Body copy.
    pub body: Color32,
    /// Secondary text.
    pub secondary: Color32,
    /// Default text.
    pub text: Color32,
    /// Headlines, selected items, primary button.
    pub bright: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    /// Hairlines between sections.
    pub line: Color32,
    /// Window and button borders.
    pub border: Color32,
    pub hover: Color32,
    pub selected: Color32,
    /// Errors, conflicts, destructive actions.
    pub red: Color32,
    // Markdown text, in the editor and the preview.
    pub h1: Color32,
    pub h2: Color32,
    /// Headings of level 3 and below.
    pub h3: Color32,
    pub bold: Color32,
    pub italic: Color32,
    /// Inline `code`.
    pub code: Color32,
    pub quote: Color32,
    // Code blocks.
    pub keyword: Color32,
    pub string: Color32,
    /// Numbers and constants (`true`, `null`).
    pub number: Color32,
    pub func: Color32,
    pub type_: Color32,
    pub comment: Color32,
}

/// Field names in the order they appear in a theme file, with a short description.
pub const FIELDS: &[(&str, &str)] = &[
    ("bg", "Background"),
    ("panel", "Sidebars & dialogs"),
    ("raised", "Inputs"),
    ("strong", "Strong borders"),
    ("muted", "Hint text"),
    ("body", "Body text"),
    ("secondary", "Secondary text"),
    ("text", "Text"),
    ("bright", "Headlines"),
    ("accent", "Accent"),
    ("accent_text", "Accent text"),
    ("line", "Hairlines"),
    ("border", "Borders"),
    ("hover", "Hover"),
    ("selected", "Selected"),
    ("red", "Errors"),
    ("h1", "Heading 1"),
    ("h2", "Heading 2"),
    ("h3", "Heading 3+"),
    ("bold", "Bold"),
    ("italic", "Italic"),
    ("code", "Inline code"),
    ("quote", "Quotes"),
    ("keyword", "Code keywords"),
    ("string", "Code strings"),
    ("number", "Code numbers"),
    ("func", "Code functions"),
    ("type", "Code types"),
    ("comment", "Code comments"),
];

impl Palette {
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Color32> {
        Some(match key {
            "bg" => &mut self.bg,
            "panel" => &mut self.panel,
            "raised" => &mut self.raised,
            "strong" => &mut self.strong,
            "muted" => &mut self.muted,
            "body" => &mut self.body,
            "secondary" => &mut self.secondary,
            "text" => &mut self.text,
            "bright" => &mut self.bright,
            "accent" => &mut self.accent,
            "accent_text" => &mut self.accent_text,
            "line" => &mut self.line,
            "border" => &mut self.border,
            "hover" => &mut self.hover,
            "selected" => &mut self.selected,
            "red" => &mut self.red,
            "h1" => &mut self.h1,
            "h2" => &mut self.h2,
            "h3" => &mut self.h3,
            "bold" => &mut self.bold,
            "italic" => &mut self.italic,
            "code" => &mut self.code,
            "quote" => &mut self.quote,
            "keyword" => &mut self.keyword,
            "string" => &mut self.string,
            "number" => &mut self.number,
            "func" => &mut self.func,
            "type" => &mut self.type_,
            "comment" => &mut self.comment,
            _ => return None,
        })
    }

    pub fn get(&self, key: &str) -> Option<Color32> {
        self.clone().get_mut(key).map(|c| *c)
    }
}

fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub fn graphite() -> Palette {
    Palette {
        dark: true,
        bg: rgb(0x131518),
        panel: rgb(0x1a1d21),
        raised: rgb(0x262a30),
        strong: rgb(0x353a41),
        muted: rgb(0x6b727c),
        body: rgb(0x8f96a0),
        secondary: rgb(0xb3b9c1),
        text: rgb(0xe8eaed),
        bright: Color32::WHITE,
        accent: rgb(0x7cc9bb),
        accent_text: rgb(0xa6dbd2),
        line: Color32::from_white_alpha(20),
        border: Color32::from_white_alpha(28),
        hover: Color32::from_white_alpha(10),
        selected: Color32::from_white_alpha(20),
        red: rgb(0xe08f8f),
        h1: rgb(0x7cc9bb),
        h2: rgb(0x8fb4e8),
        h3: rgb(0xc3a6e8),
        bold: rgb(0xe8c08f),
        italic: rgb(0xe0a3c4),
        code: rgb(0xe6a57e),
        quote: rgb(0x9fc79a),
        keyword: rgb(0xc49ae8),
        string: rgb(0xa3d18f),
        number: rgb(0xe8b07c),
        func: rgb(0x7fb6e8),
        type_: rgb(0x7cc9bb),
        comment: rgb(0x6b727c),
    }
}

pub fn dark() -> Palette {
    Palette {
        dark: true,
        bg: rgb(0x0b0b0c),
        panel: rgb(0x111113),
        raised: rgb(0x1c1c1f),
        strong: rgb(0x2c2c30),
        muted: rgb(0x68686f),
        body: rgb(0x95959c),
        secondary: rgb(0xb9b9c0),
        text: rgb(0xebebee),
        bright: Color32::WHITE,
        accent: rgb(0x7cc9bb),
        accent_text: rgb(0xa6dbd2),
        line: Color32::from_white_alpha(16),
        border: Color32::from_white_alpha(24),
        hover: Color32::from_white_alpha(9),
        selected: Color32::from_white_alpha(18),
        red: rgb(0xe08f8f),
        h1: rgb(0x7cc9bb),
        h2: rgb(0x8fb4e8),
        h3: rgb(0xc3a6e8),
        bold: rgb(0xe8c08f),
        italic: rgb(0xe0a3c4),
        code: rgb(0xe6a57e),
        quote: rgb(0x9fc79a),
        keyword: rgb(0xc49ae8),
        string: rgb(0xa3d18f),
        number: rgb(0xe8b07c),
        func: rgb(0x7fb6e8),
        type_: rgb(0x7cc9bb),
        comment: rgb(0x68686f),
    }
}

pub fn light() -> Palette {
    Palette {
        dark: false,
        bg: rgb(0xf8f8f6),
        panel: rgb(0xefefec),
        raised: rgb(0xe5e5e1),
        strong: rgb(0xcfd0cb),
        muted: rgb(0x8a8d93),
        body: rgb(0x5c6169),
        secondary: rgb(0x40454c),
        text: rgb(0x1e2126),
        bright: rgb(0x0b0c0e),
        accent: rgb(0x2f8f80),
        accent_text: rgb(0x23786b),
        line: Color32::from_black_alpha(20),
        border: Color32::from_black_alpha(30),
        hover: Color32::from_black_alpha(10),
        selected: Color32::from_black_alpha(18),
        red: rgb(0xc0504d),
        h1: rgb(0x23786b),
        h2: rgb(0x2f62b0),
        h3: rgb(0x7a4bb5),
        bold: rgb(0xa5620f),
        italic: rgb(0xb03f7a),
        code: rgb(0xb4532a),
        quote: rgb(0x4d7a44),
        keyword: rgb(0x8a3fc2),
        string: rgb(0x3d7d2a),
        number: rgb(0xb85c00),
        func: rgb(0x2f62b0),
        type_: rgb(0x23786b),
        comment: rgb(0x8a8d93),
    }
}

thread_local! {
    static CURRENT: Cell<Palette> = Cell::new(graphite());
    static GENERATION: Cell<u64> = const { Cell::new(0) };
}

/// Changes every time a palette is applied, so caches of coloured text know to rebuild.
pub fn generation() -> u64 {
    GENERATION.with(Cell::get)
}

/// The palette in use. Cheap: a copy out of a thread-local.
pub fn th() -> Palette {
    CURRENT.with(Cell::get)
}

pub fn line() -> Color32 {
    th().line
}
pub fn hover() -> Color32 {
    th().hover
}
pub fn selected() -> Color32 {
    th().selected
}

/// `c` at a new alpha (0–255), for tints of the accent.
pub fn alpha(c: Color32, a: u8) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// `fg` painted over an opaque `bg`, as an opaque colour.
pub fn over(bg: Color32, fg: Color32) -> Color32 {
    let a = fg.a() as f32 / 255.0;
    let mix = |b: u8, f: u8| (f as f32 + b as f32 * (1.0 - a)).round().min(255.0) as u8;
    Color32::from_rgb(mix(bg.r(), fg.r()), mix(bg.g(), fg.g()), mix(bg.b(), fg.b()))
}

pub fn apply(ctx: &egui::Context, p: &Palette) {
    CURRENT.with(|c| c.set(*p));
    GENERATION.with(|g| g.set(g.get() + 1));
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = p.bg;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.bg;
    v.faint_bg_color = p.panel;
    v.text_edit_bg_color = Some(p.bg);
    v.hyperlink_color = p.accent;
    v.error_fg_color = p.red;
    v.override_text_color = None;
    v.selection.bg_fill = alpha(p.accent, 60);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    let shade = if p.dark { 160 } else { 40 };
    v.window_shadow = Shadow { offset: [0, 20], blur: 60, spread: 0, color: Color32::from_black_alpha(shade) };
    v.popup_shadow = Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(shade / 4 * 3) };

    let r = CornerRadius::same(6);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    // egui draws panel dividers with this colour made opaque: blend it ourselves.
    w.noninteractive.bg_stroke = Stroke::new(1.0, over(p.bg, p.line));
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = r;

    w.inactive.bg_fill = p.raised;
    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0, p.secondary);
    w.inactive.corner_radius = r;

    w.hovered.bg_fill = p.strong;
    w.hovered.weak_bg_fill = p.hover;
    w.hovered.bg_stroke = Stroke::new(1.0, p.border);
    w.hovered.fg_stroke = Stroke::new(1.0, p.text);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.strong;
    w.active.weak_bg_fill = p.selected;
    w.active.bg_stroke = Stroke::new(1.0, p.border);
    w.active.fg_stroke = Stroke::new(1.0, p.bright);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;

    w.open.weak_bg_fill = p.selected;
    w.open.bg_fill = p.raised;
    w.open.fg_stroke = Stroke::new(1.0, p.text);
    w.open.corner_radius = r;

    ctx.set_visuals(v);
    ctx.data_mut(|d| {
        d.insert_temp(
            egui::Id::NULL,
            egui_commonmark_backend::MarkdownStyle {
                headings: [p.h1, p.h2, p.h3, p.h3, p.h3, p.h3],
                strong: p.bold,
                emphasis: p.italic,
                code: p.code,
                quote: p.quote,
                highlight: crate::code::highlight,
            },
        )
    });
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.menu_margin = egui::Margin::same(6);
        s.spacing.scroll.floating = true;
    });
}

// ---------------------------------------------------------------- theme files

#[derive(Clone, PartialEq, Debug)]
pub struct Theme {
    pub name: String,
    /// None for the built-in themes, which can't be changed (duplicate them instead).
    pub file: Option<PathBuf>,
    pub palette: Palette,
}

pub const DEFAULT: &str = "Graphite";

pub fn dir() -> Option<PathBuf> {
    crate::settings::config_dir().map(|d| d.join("themes"))
}

fn hex(c: Color32) -> String {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    if a == 255 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") }
}

pub fn parse_color(s: &str) -> Option<Color32> {
    let h = s.trim().trim_matches('"').strip_prefix('#')?;
    let n = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
    match h.len() {
        6 => Some(Color32::from_rgb(n(0)?, n(2)?, n(4)?)),
        8 => Some(Color32::from_rgba_unmultiplied(n(0)?, n(2)?, n(4)?, n(6)?)),
        3 => {
            let d = |i: usize| u8::from_str_radix(h.get(i..i + 1)?, 16).ok().map(|v| v * 17);
            Some(Color32::from_rgb(d(0)?, d(1)?, d(2)?))
        }
        _ => None,
    }
}

impl Theme {
    /// The text of a `.theme` file.
    pub fn to_text(&self) -> String {
        let mut s = format!(
            "# Zenne theme. Colours are #rrggbb, or #rrggbbaa with transparency.\n# Drop this file on the Zenne window to install it.\n\nname = {}\ndark = {}\n\n",
            self.name, self.palette.dark
        );
        for (k, what) in FIELDS {
            let c = self.palette.get(k).unwrap_or_default();
            s.push_str(&format!("{k:<12}= {:<10} # {what}\n", hex(c)));
        }
        s
    }

    /// Parse theme text. Missing colours come from Graphite (or Light when `dark = false`).
    pub fn parse(text: &str, fallback_name: &str) -> Theme {
        // `key = value  # comment`; colour values start with '#', so comments need a space before.
        let kv: Vec<(&str, &str)> = text
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim(), v.trim().split(" #").next().unwrap_or("").trim()))
            .collect();
        let value = |key: &str| kv.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
        let dark = value("dark").is_none_or(|v| !v.starts_with("false"));
        let mut palette = if dark { graphite() } else { light() };
        palette.dark = dark;
        for (k, _) in FIELDS {
            if let Some(c) = value(k).and_then(parse_color) {
                *palette.get_mut(k).unwrap() = c;
            }
        }
        // Only an accent given: make its text colour match (lighter on dark, darker on light).
        if value("accent").is_some() && value("accent_text").is_none() {
            let [r, g, b, _] = palette.accent.to_srgba_unmultiplied();
            let toward = if dark { 255.0 } else { 0.0 };
            let mix = |c: u8| (c as f32 + (toward - c as f32) * 0.3).round() as u8;
            palette.accent_text = Color32::from_rgb(mix(r), mix(g), mix(b));
        }
        let name = value("name").map(|n| n.trim_matches('"').trim()).filter(|n| !n.is_empty()).unwrap_or(fallback_name);
        Theme { name: name.to_string(), file: None, palette }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(f) = &self.file else { return Ok(()) };
        if let Some(d) = f.parent() {
            fs::create_dir_all(d)?;
        }
        fs::write(f, self.to_text())
    }
}

/// Built-in themes followed by the files in the themes folder.
pub fn load_all() -> Vec<Theme> {
    let mut out = vec![
        Theme { name: "Graphite".into(), file: None, palette: graphite() },
        Theme { name: "Dark".into(), file: None, palette: dark() },
        Theme { name: "Light".into(), file: None, palette: light() },
    ];
    let mut files: Vec<PathBuf> = dir()
        .and_then(|d| fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "theme"))
        .collect();
    files.sort();
    for f in files {
        let Ok(text) = fs::read_to_string(&f) else { continue };
        let stem = crate::vault::note_name(&f);
        let mut t = Theme::parse(&text, &stem);
        if out.iter().any(|o| o.name == t.name) {
            t.name = stem;
        }
        t.file = Some(f);
        out.push(t);
    }
    out
}

/// A free file path in the themes folder for a theme called `name`.
pub fn new_file(name: &str) -> Option<PathBuf> {
    let d = dir()?;
    let stem = crate::vault::sanitize(name);
    Some(crate::vault::unique_path(&d, if stem.is_empty() { "Theme" } else { &stem }, "theme"))
}

/// Install theme text (pasted or dropped) into the themes folder. Returns its name.
pub fn import(text: &str, fallback_name: &str) -> std::io::Result<String> {
    let mut t = Theme::parse(text, fallback_name);
    let taken: Vec<String> = load_all().into_iter().map(|t| t.name).collect();
    let base = t.name.clone();
    let mut n = 1;
    while taken.contains(&t.name) {
        n += 1;
        t.name = format!("{base} {n}");
    }
    t.file = new_file(&t.name);
    t.save()?;
    Ok(t.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        for p in [graphite(), dark(), light()] {
            let t = Theme { name: "X".into(), file: None, palette: p };
            let back = Theme::parse(&t.to_text(), "Y");
            assert_eq!(back.name, "X");
            for (k, _) in FIELDS {
                let (a, b) = (p.get(k).unwrap().to_srgba_unmultiplied(), back.palette.get(k).unwrap().to_srgba_unmultiplied());
                assert!(a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1), "{k}: {a:?} vs {b:?}");
            }
            assert_eq!(back.palette.dark, p.dark);
        }
    }

    #[test]
    fn partial_files_fill_in() {
        let t = Theme::parse("name = Mine\naccent = #ff8800\n", "f");
        assert_eq!(t.name, "Mine");
        assert_eq!(t.palette.accent, Color32::from_rgb(0xff, 0x88, 0));
        assert_eq!(t.palette.bg, graphite().bg);
        assert_eq!(parse_color("#fff"), Some(Color32::WHITE));
        // accent_text follows a lone accent.
        assert_ne!(t.palette.accent_text, graphite().accent_text);
    }
}
