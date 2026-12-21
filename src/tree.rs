//! Sidebar folder tree with context menus and drag-to-move.

use crate::theme::*;
use crate::vault::Entry;
use egui::{Align2, CornerRadius, FontId, Sense, Stroke, Ui, pos2, vec2};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub enum Action {
    Open(PathBuf),
    NewNote(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
    Delete(PathBuf),
    Move(PathBuf, PathBuf),
}

const ROW_H: f32 = 26.0;
const INDENT: f32 = 14.0;

pub fn show(
    ui: &mut Ui,
    dir: &Entry,
    expanded: &mut HashSet<PathBuf>,
    active: Option<&Path>,
    changes: &HashMap<PathBuf, char>,
    depth: usize,
    out: &mut Vec<Action>,
) {
    for e in &dir.children {
        row(ui, e, expanded, active, changes, depth, out);
        if e.is_dir && expanded.contains(&e.path) {
            show(ui, e, expanded, active, changes, depth + 1, out);
        }
    }
}

fn row(
    ui: &mut Ui,
    e: &Entry,
    expanded: &mut HashSet<PathBuf>,
    active: Option<&Path>,
    changes: &HashMap<PathBuf, char>,
    depth: usize,
    out: &mut Vec<Action>,
) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click_and_drag());
    let is_active = active == Some(e.path.as_path());
    let open = expanded.contains(&e.path);

    if resp.drag_started() {
        resp.dnd_set_drag_payload(e.path.clone());
    }
    let drop_hover = e.is_dir && resp.dnd_hover_payload::<PathBuf>().is_some();
    if e.is_dir
        && let Some(src) = resp.dnd_release_payload::<PathBuf>()
    {
        out.push(Action::Move((*src).clone(), e.path.clone()));
    }

    let p = ui.painter();
    if is_active || drop_hover {
        p.rect_filled(rect, CornerRadius::same(6), selected());
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(6), hover());
    }
    if drop_hover {
        p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, th().accent), egui::StrokeKind::Inside);
    }

    let x = rect.left() + 8.0 + depth as f32 * INDENT;
    let cy = rect.center().y;
    // Faint guide lines for nesting.
    for d in 0..depth {
        let gx = rect.left() + 12.0 + d as f32 * INDENT;
        p.line_segment([pos2(gx, rect.top()), pos2(gx, rect.bottom())], Stroke::new(1.0, line()));
    }
    let name = if e.is_dir { e.name.as_str() } else { e.name.strip_suffix(".md").unwrap_or(&e.name) };
    let (text_x, color) = if e.is_dir {
        let c = pos2(x + 4.0, cy);
        let s = Stroke::new(1.4, th().muted);
        if open {
            p.line_segment([c + vec2(-3.5, -1.5), c + vec2(0.0, 2.0)], s);
            p.line_segment([c + vec2(0.0, 2.0), c + vec2(3.5, -1.5)], s);
        } else {
            p.line_segment([c + vec2(-1.5, -3.5), c + vec2(2.0, 0.0)], s);
            p.line_segment([c + vec2(2.0, 0.0), c + vec2(-1.5, 3.5)], s);
        }
        (x + 16.0, th().secondary)
    } else {
        let c = if is_active {
            th().bright
        } else if changes.contains_key(&e.path) {
            th().accent_text
        } else {
            th().body
        };
        (x + 4.0, c)
    };
    // Git change marker on the right edge.
    let mark_w = if let Some(code) = changes.get(&e.path) {
        p.text(pos2(rect.right() - 8.0, cy), Align2::RIGHT_CENTER, code, FontId::proportional(11.5), th().accent.gamma_multiply(0.8));
        18.0
    } else if e.is_dir && changes.keys().any(|c| c.starts_with(&e.path)) {
        p.circle_filled(pos2(rect.right() - 11.0, cy), 2.5, th().accent.gamma_multiply(0.6));
        18.0
    } else {
        0.0
    };
    let galley = p.layout(name.to_string(), FontId::proportional(13.5), color, f32::INFINITY);
    let clip = rect.with_min_x(text_x).with_max_x(rect.right() - mark_w);
    ui.painter()
        .with_clip_rect(clip.intersect(ui.clip_rect()))
        .galley(pos2(text_x, cy - galley.size().y / 2.0), galley, color);
    if resp.dragged() {
        ui.painter().text(
            ui.input(|i| i.pointer.hover_pos()).unwrap_or_default() + vec2(14.0, 0.0),
            Align2::LEFT_CENTER,
            name,
            FontId::proportional(13.0),
            th().accent_text,
        );
    }

    if resp.clicked() {
        if e.is_dir {
            if !expanded.remove(&e.path) {
                expanded.insert(e.path.clone());
            }
        } else {
            out.push(Action::Open(e.path.clone()));
        }
    }
    resp.context_menu(|ui| {
        if e.is_dir {
            if ui.button("New note").clicked() {
                out.push(Action::NewNote(e.path.clone()));
            }
            if ui.button("New folder").clicked() {
                out.push(Action::NewFolder(e.path.clone()));
            }
            ui.separator();
        }
        if ui.button("Rename").clicked() {
            out.push(Action::Rename(e.path.clone()));
        }
        if ui.button("Move to trash").clicked() {
            out.push(Action::Delete(e.path.clone()));
        }
    });
}
