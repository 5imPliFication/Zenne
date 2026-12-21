//! System font discovery and installing the chosen fonts into egui.
//!
//! Families used by the app: Proportional (interface), Monospace (code),
//! and the named families `editor` / `editor-bold` for note text.

use crate::settings::{FontRef, Settings};
use egui::{FontData, FontDefinitions, FontFamily};
use std::collections::BTreeMap;
use std::sync::Arc;

pub fn editor() -> FontFamily {
    FontFamily::Name("editor".into())
}
pub fn editor_bold() -> FontFamily {
    FontFamily::Name("editor-bold".into())
}

pub struct Family {
    pub name: String,
    pub mono: bool,
    pub regular: FontRef,
    pub bold: Option<FontRef>,
}

/// Every installed font family with its regular and (if any) bold face. Takes ~100 ms.
pub fn scan() -> Vec<Family> {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    let mut by_family: BTreeMap<String, Vec<&fontdb::FaceInfo>> = BTreeMap::new();
    for face in db.faces() {
        if !matches!(face.source, fontdb::Source::File(_)) {
            continue;
        }
        if let Some((name, _)) = face.families.first() {
            by_family.entry(name.clone()).or_default().push(face);
        }
    }
    let to_ref = |name: &str, f: &fontdb::FaceInfo| {
        let path = match &f.source {
            fontdb::Source::File(p) => p.clone(),
            _ => unreachable!(),
        };
        FontRef { name: name.to_string(), path, index: f.index }
    };
    by_family
        .into_iter()
        .filter_map(|(name, faces)| {
            let upright: Vec<_> = faces.iter().filter(|f| f.style == fontdb::Style::Normal).collect();
            let pick = |target: i32| {
                upright.iter().min_by_key(|f| (f.weight.0 as i32 - target).abs()).map(|f| **f)
            };
            let regular = pick(400)?;
            let bold = pick(700).filter(|b| b.weight.0 >= 600 && b.id != regular.id);
            Some(Family {
                mono: regular.monospaced,
                regular: to_ref(&name, regular),
                bold: bold.map(|b| to_ref(&name, b)),
                name,
            })
        })
        .collect()
}

pub fn install(ctx: &egui::Context, s: &Settings) {
    let mut defs = FontDefinitions::default();
    let mut load = |key: &str, f: &Option<FontRef>| -> Option<String> {
        let f = f.as_ref()?;
        let bytes = std::fs::read(&f.path).ok()?;
        let mut data = FontData::from_owned(bytes);
        data.index = f.index;
        defs.font_data.insert(key.to_string(), Arc::new(data));
        Some(key.to_string())
    };
    let ui = load("user-ui", &s.ui_font);
    let code = load("user-code", &s.code_font);
    let ed = load("user-editor", &s.editor_font);
    let mut ed_bold = load("user-editor-bold", &s.editor_bold);

    // No separate bold file: if the editor font is variable, render it at a heavier weight.
    if ed_bold.is_none()
        && let Some(regular) = ed.as_ref().and_then(|k| defs.font_data.get(k)).cloned()
        && let Some(axis) = regular.variation_axes().into_iter().find(|a| a.tag == egui::epaint::text::Tag::new(b"wght"))
    {
        let mut bold = (*regular).clone();
        bold.tweak.coords = egui::epaint::text::VariationCoords::new([(*b"wght", 650.0f32.clamp(axis.range.min, axis.range.max))]);
        defs.font_data.insert("user-editor-bold".into(), Arc::new(bold));
        ed_bold = Some("user-editor-bold".into());
    }

    let base = defs.families[&FontFamily::Proportional].clone();
    let with = |first: Option<String>, rest: &[String]| first.into_iter().chain(rest.iter().cloned()).collect::<Vec<_>>();
    if let Some(ui) = &ui {
        defs.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, ui.clone());
    }
    if let Some(code) = code {
        defs.families.get_mut(&FontFamily::Monospace).unwrap().insert(0, code);
    }
    // Editor falls back to the interface font, then the built-in fonts.
    let ed_base = with(ui, &base);
    defs.families.insert(editor(), with(ed.clone(), &ed_base));
    defs.families.insert(editor_bold(), with(ed_bold.or(ed), &ed_base));
    ctx.set_fonts(defs);
    ctx.set_zoom_factor(s.ui_scale);
}
