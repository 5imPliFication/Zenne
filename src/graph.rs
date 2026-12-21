//! Vault graph: notes as nodes, [[wikilinks]] as edges, force-directed layout.

use crate::theme::*;
use crate::vault::{Vault, note_name};
use egui::{Align2, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2, vec2};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// Pan / zoom shared by the graph and the mind map.
pub struct Camera {
    pub offset: Vec2,
    pub zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self { offset: Vec2::ZERO, zoom: 1.0 }
    }
}

impl Camera {
    pub fn to_screen(&self, rect: Rect, p: Pos2) -> Pos2 {
        rect.center() + self.offset + p.to_vec2() * self.zoom
    }
    pub fn to_world(&self, rect: Rect, s: Pos2) -> Pos2 {
        ((s - rect.center() - self.offset) / self.zoom).to_pos2()
    }
    /// Scroll to zoom around the pointer, drag on empty space to pan.
    pub fn handle(&mut self, ui: &Ui, rect: Rect, bg: &egui::Response, can_pan: bool) {
        if can_pan && bg.dragged() {
            self.offset += bg.drag_delta();
        }
        if bg.hovered() {
            let (scroll, zoom_delta, ptr) =
                ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.pointer.hover_pos()));
            let factor = zoom_delta * (scroll * 0.0015).exp();
            if factor != 1.0 && let Some(ptr) = ptr {
                let world = self.to_world(rect, ptr);
                self.zoom = (self.zoom * factor).clamp(0.1, 5.0);
                self.offset = ptr - rect.center() - world.to_vec2() * self.zoom;
            }
        }
    }
}

struct Node {
    key: String,
    path: Option<PathBuf>, // None = link to a note that doesn't exist yet
    label: String,
    pos: Vec2,
    vel: Vec2,
    degree: usize,
}

#[derive(Default)]
pub struct Graph {
    nodes: Vec<Node>,
    edges: Vec<(usize, usize)>,
    neighbors: Vec<HashSet<usize>>,
    pub camera: Camera,
    drag: Option<usize>,
    energy: f32,
}

pub enum GraphClick {
    Open(PathBuf),
    Create(String),
}

impl Graph {
    /// Rebuild from the vault's link index, keeping positions of known nodes.
    pub fn rebuild(&mut self, vault: &Vault) {
        let old: HashMap<String, Vec2> = self.nodes.drain(..).map(|n| (n.key, n.pos)).collect();
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut nodes = Vec::new();
        let mut add = |key: String, path: Option<PathBuf>, label: String, nodes: &mut Vec<Node>| {
            *index.entry(key.clone()).or_insert_with(|| {
                let i = nodes.len();
                // Phyllotaxis spiral for fresh nodes: spread out, deterministic.
                let a = i as f32 * 2.399_963;
                let r = 30.0 * (i as f32 + 1.0).sqrt();
                let pos = old.get(&key).copied().unwrap_or(vec2(a.cos() * r, a.sin() * r));
                nodes.push(Node { key, path, label, pos, vel: Vec2::ZERO, degree: 0 });
                i
            })
        };
        let notes = vault.notes_sorted();
        for p in &notes {
            add(p.to_string_lossy().into_owned(), Some(p.clone()), note_name(p), &mut nodes);
        }
        let mut edges = HashSet::new();
        for p in &notes {
            let a = add(p.to_string_lossy().into_owned(), Some(p.clone()), note_name(p), &mut nodes);
            for t in &vault.links[p] {
                let b = match vault.resolve(t) {
                    Some(q) => add(q.to_string_lossy().into_owned(), Some(q.clone()), note_name(&q), &mut nodes),
                    None => add(format!("?{}", t.to_lowercase()), None, t.clone(), &mut nodes),
                };
                if a != b {
                    edges.insert((a.min(b), a.max(b)));
                }
            }
        }
        self.neighbors = vec![HashSet::new(); nodes.len()];
        for &(a, b) in &edges {
            nodes[a].degree += 1;
            nodes[b].degree += 1;
            self.neighbors[a].insert(b);
            self.neighbors[b].insert(a);
        }
        self.nodes = nodes;
        self.edges = edges.into_iter().collect();
        self.energy = f32::MAX;
    }

    fn step(&mut self) {
        let n = self.nodes.len();
        let mut force = vec![Vec2::ZERO; n];
        for i in 0..n {
            for j in i + 1..n {
                let d = self.nodes[i].pos - self.nodes[j].pos;
                let dist2 = d.length_sq().max(25.0);
                let f = d / dist2.sqrt() * (2400.0 / dist2);
                force[i] += f;
                force[j] -= f;
            }
        }
        for &(a, b) in &self.edges {
            let d = self.nodes[b].pos - self.nodes[a].pos;
            let len = d.length().max(0.01);
            let f = d / len * (len - 70.0) * 0.04;
            force[a] += f;
            force[b] -= f;
        }
        self.energy = 0.0;
        for (i, node) in self.nodes.iter_mut().enumerate() {
            if self.drag == Some(i) {
                node.vel = Vec2::ZERO;
                continue;
            }
            let f = force[i] - node.pos * 0.012;
            node.vel = { let v = node.vel + f; if v.length() > 30.0 { v.normalized() * 30.0 } else { v } } * 0.82;
            node.pos += node.vel;
            self.energy += node.vel.length_sq();
        }
    }

    fn radius(&self, i: usize) -> f32 {
        4.0 + (self.nodes[i].degree as f32).sqrt() * 2.2
    }

    pub fn show(&mut self, ui: &mut Ui, active: Option<&PathBuf>) -> Option<GraphClick> {
        let n = self.nodes.len();
        if self.energy > 0.02 * n as f32 || self.drag.is_some() {
            for _ in 0..2 {
                self.step();
            }
            ui.ctx().request_repaint();
        }

        let (rect, bg) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let cam = &self.camera;
        let ptr = ui.input(|i| i.pointer.hover_pos());

        // Hit-test nodes (topmost = last drawn).
        let hovered = ptr.filter(|p| rect.contains(*p)).and_then(|p| {
            (0..n).rev().find(|&i| {
                let s = cam.to_screen(rect, self.nodes[i].pos.to_pos2());
                s.distance(p) <= self.radius(i) * cam.zoom.max(0.6) + 3.0
            })
        });

        // Dragging nodes vs panning.
        if bg.drag_started() {
            self.drag = hovered;
        }
        if let (Some(i), Some(p)) = (self.drag, ptr)
            && bg.dragged()
        {
            self.nodes[i].pos = self.camera.to_world(rect, p).to_vec2();
            self.energy = f32::MAX;
        }
        if bg.drag_stopped() {
            self.drag = None;
        }
        self.camera.handle(ui, rect, &bg, self.drag.is_none());
        let cam = &self.camera;

        let focus = self.drag.or(hovered).or_else(|| {
            active.and_then(|a| self.nodes.iter().position(|nd| nd.path.as_ref() == Some(a)))
        });
        let lit = |i: usize| focus.is_some_and(|f| f == i || self.neighbors[f].contains(&i));

        for &(a, b) in &self.edges {
            let pa = cam.to_screen(rect, self.nodes[a].pos.to_pos2());
            let pb = cam.to_screen(rect, self.nodes[b].pos.to_pos2());
            let on = focus.is_some_and(|f| f == a || f == b);
            let c = if on { th().accent.gamma_multiply(0.7) } else { th().border };
            painter.line_segment([pa, pb], Stroke::new(if on { 1.4 } else { 1.0 }, c));
        }

        let show_all_labels = cam.zoom > 0.9;
        for i in 0..n {
            let node = &self.nodes[i];
            let p = cam.to_screen(rect, node.pos.to_pos2());
            if !rect.expand(40.0).contains(p) {
                continue;
            }
            let r = self.radius(i) * cam.zoom.clamp(0.6, 2.0);
            let is_active = node.path.is_some() && node.path.as_ref() == active;
            let dimmed = focus.is_some() && !lit(i);
            let mut fill = if node.path.is_none() {
                th().muted
            } else if is_active || Some(i) == focus {
                th().accent
            } else if lit(i) {
                th().accent_text
            } else {
                th().secondary
            };
            if dimmed {
                fill = fill.gamma_multiply(0.35);
            }
            if node.path.is_none() {
                painter.circle_stroke(p, r, Stroke::new(1.2, fill));
            } else {
                painter.circle_filled(p, r, fill);
            }
            if show_all_labels || lit(i) || is_active {
                let col = if dimmed { th().muted.gamma_multiply(0.6) } else if lit(i) { th().text } else { th().body };
                painter.text(
                    p + vec2(0.0, r + 4.0),
                    Align2::CENTER_TOP,
                    &node.label,
                    FontId::proportional(12.0 * cam.zoom.clamp(0.8, 1.4)),
                    col,
                );
            }
        }

        if n == 0 {
            painter.text(rect.center(), Align2::CENTER_CENTER, "No notes yet", FontId::proportional(14.0), th().muted);
        }
        painter.text(
            rect.left_bottom() + vec2(16.0, -14.0),
            Align2::LEFT_BOTTOM,
            format!(
                "{} notes · {} links    scroll to zoom · drag to pan or move · double-click to reset",
                self.nodes.iter().filter(|n| n.path.is_some()).count(),
                self.edges.len()
            ),
            FontId::proportional(12.0),
            th().muted,
        );

        if hovered.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if bg.clicked()
            && let Some(i) = hovered
        {
            let node = &self.nodes[i];
            return Some(match &node.path {
                Some(p) => GraphClick::Open(p.clone()),
                None => GraphClick::Create(node.label.clone()),
            });
        }
        if bg.double_clicked() && hovered.is_none() {
            self.camera = Camera::default();
        }
        None
    }
}

