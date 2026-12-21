//! Mind map of the current note: headings and list items as a tree.

use crate::graph::Camera;
use crate::theme::*;
use egui::epaint::CubicBezierShape;
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use std::collections::HashSet;

const ROW: f32 = 34.0;
const GAP: f32 = 56.0;
const MAX_W: f32 = 260.0;

struct MNode {
    label: String,
    /// Char offset of the source line, for jumping into the editor.
    offset: usize,
    heading: bool,
    depth: usize,
    children: Vec<usize>,
    pos: Pos2, // left-center of the label, world space
    w: f32,
}

#[derive(Default)]
pub struct MindMap {
    key: (String, String),
    nodes: Vec<MNode>,
    collapsed: HashSet<String>,
    pub camera: Camera,
}

impl MindMap {
    pub fn show(&mut self, ui: &mut Ui, title: &str, text: &str) -> Option<usize> {
        if self.key.0 != title || self.key.1 != text {
            if self.key.0 != title {
                self.camera = Camera::default();
                self.collapsed.clear();
            }
            self.key = (title.to_string(), text.to_string());
            self.nodes = parse(title, text);
            self.measure(ui);
        }
        self.layout();

        let (rect, bg) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        self.camera.handle(ui, rect, &bg, true);
        let painter = ui.painter_at(rect);
        let cam = &self.camera;
        let z = cam.zoom;
        let ptr = ui.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p));

        let mut visible = Vec::new();
        self.visit(0, &mut visible);

        let mut hovered_label = None;
        let mut hovered_toggle = None;
        for &i in &visible {
            let n = &self.nodes[i];
            let p = cam.to_screen(rect, n.pos);
            let lr = Rect::from_min_size(p - vec2(6.0, 13.0) * z, vec2(n.w + 12.0, 26.0) * z);
            let tc = p + vec2(n.w + 10.0, 0.0) * z;
            if let Some(ptr) = ptr {
                if !n.children.is_empty() && ptr.distance(tc) < 8.0 * z.max(0.8) {
                    hovered_toggle = Some(i);
                } else if lr.contains(ptr) {
                    hovered_label = Some(i);
                }
            }
        }

        // Branches.
        for &i in &visible {
            let n = &self.nodes[i];
            if self.collapsed.contains(&key(n)) {
                continue;
            }
            let from = cam.to_screen(rect, n.pos + vec2(n.w + 10.0, 0.0));
            for &c in &n.children {
                let to = cam.to_screen(rect, self.nodes[c].pos - vec2(8.0, 0.0));
                let dx = (to.x - from.x) * 0.5;
                let col = if n.depth == 0 { th().accent.gamma_multiply(0.55) } else { th().border };
                painter.add(CubicBezierShape::from_points_stroke(
                    [from, from + vec2(dx, 0.0), to - vec2(dx, 0.0), to],
                    false,
                    Color32::TRANSPARENT,
                    Stroke::new(1.3 * z.clamp(0.7, 1.5), col),
                ));
            }
        }

        // Labels.
        for &i in &visible {
            let n = &self.nodes[i];
            let p = cam.to_screen(rect, n.pos);
            let size = font_size(n) * z;
            if size < 3.0 {
                continue;
            }
            let hot = hovered_label == Some(i);
            if n.depth == 0 {
                let r = Rect::from_min_size(p - vec2(12.0, 18.0) * z, vec2(n.w + 24.0, 36.0) * z);
                painter.rect(r, CornerRadius::same(10), th().panel, Stroke::new(1.0, th().accent), StrokeKind::Inside);
            } else if hot {
                let r = Rect::from_min_size(p - vec2(6.0, 13.0) * z, vec2(n.w + 12.0, 26.0) * z);
                painter.rect_filled(r, CornerRadius::same(6), hover());
            }
            let col = match (n.depth, n.heading) {
                (0, _) => th().bright,
                (_, true) if n.depth == 1 => th().text,
                (_, true) => th().secondary,
                _ => th().body,
            };
            let galley = painter.layout(
                n.label.clone(),
                FontId::proportional(size),
                if hot { th().bright } else { col },
                MAX_W * z,
            );
            painter.galley(p - vec2(0.0, galley.size().y / 2.0), galley, col);

            if !n.children.is_empty() {
                let tc = p + vec2(n.w + 10.0, 0.0) * z;
                let closed = self.collapsed.contains(&key(n));
                let c = if hovered_toggle == Some(i) { th().accent } else { th().strong };
                if closed {
                    painter.circle_filled(tc, 4.5 * z.max(0.6), c);
                } else {
                    painter.circle(tc, 3.5 * z.max(0.6), th().bg, Stroke::new(1.2, c));
                }
            }
        }

        painter.text(
            rect.left_bottom() + vec2(16.0, -14.0),
            Align2::LEFT_BOTTOM,
            "click a branch to jump to it · click a dot to fold · scroll to zoom · drag to pan",
            FontId::proportional(12.0),
            th().muted,
        );

        if hovered_label.is_some() || hovered_toggle.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if bg.clicked() {
            if let Some(i) = hovered_toggle {
                let k = key(&self.nodes[i]);
                if !self.collapsed.remove(&k) {
                    self.collapsed.insert(k);
                }
            } else if let Some(i) = hovered_label {
                return Some(self.nodes[i].offset);
            }
        }
        if bg.double_clicked() && hovered_label.is_none() {
            self.camera = Camera::default();
        }
        None
    }

    fn visit(&self, i: usize, out: &mut Vec<usize>) {
        out.push(i);
        if !self.collapsed.contains(&key(&self.nodes[i])) {
            for &c in &self.nodes[i].children {
                self.visit(c, out);
            }
        }
    }

    fn measure(&mut self, ui: &Ui) {
        for n in &mut self.nodes {
            let size = font_size(n);
            n.w = ui.fonts_mut(|f| f.layout(n.label.clone(), FontId::proportional(size), th().text, MAX_W).size().x);
        }
    }

    fn layout(&mut self) {
        if self.nodes.is_empty() {
            return;
        }
        let max_depth = self.nodes.iter().map(|n| n.depth).max().unwrap_or(0);
        let mut col_w = vec![0.0f32; max_depth + 1];
        for n in &self.nodes {
            col_w[n.depth] = col_w[n.depth].max(n.w);
        }
        let mut col_x = vec![0.0f32; max_depth + 1];
        for d in 1..=max_depth {
            col_x[d] = col_x[d - 1] + col_w[d - 1] + GAP;
        }
        let mut next_y = 0.0;
        self.place(0, &col_x, &mut next_y);
        let (rx, ry) = (col_x[max_depth] + col_w[max_depth], self.nodes[0].pos.y);
        for n in &mut self.nodes {
            n.pos -= vec2(rx / 2.0, ry);
        }
    }

    fn place(&mut self, i: usize, col_x: &[f32], next_y: &mut f32) {
        let x = col_x[self.nodes[i].depth];
        let children = self.nodes[i].children.clone();
        let y = if children.is_empty() || self.collapsed.contains(&key(&self.nodes[i])) {
            let y = *next_y;
            *next_y += ROW;
            y
        } else {
            for &c in &children {
                self.place(c, col_x, next_y);
            }
            (self.nodes[children[0]].pos.y + self.nodes[*children.last().unwrap()].pos.y) / 2.0
        };
        self.nodes[i].pos = pos2(x, y);
    }
}

fn key(n: &MNode) -> String {
    format!("{}:{}:{}", n.depth, n.offset, n.label)
}

fn font_size(n: &MNode) -> f32 {
    match (n.depth, n.heading) {
        (0, _) => 17.0,
        (1, true) => 15.0,
        _ => 13.5,
    }
}

fn parse(title: &str, text: &str) -> Vec<MNode> {
    let mut nodes = vec![MNode {
        label: title.to_string(),
        offset: 0,
        heading: true,
        depth: 0,
        children: vec![],
        pos: Pos2::ZERO,
        w: 0.0,
    }];
    // (outline level, node index); root is level 0.
    let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
    let mut heading_level = 0;
    let mut in_fence = false;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let line_offset = offset;
        offset += line.chars().count();
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
        let (level, label, heading) = if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            heading_level = hashes;
            (hashes, &trimmed[hashes + 1..], true)
        } else if let Some(rest) = list_item(trimmed) {
            let indent = line.len() - trimmed.len();
            let indent = line[..indent].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
            (heading_level + 1 + indent / 2, rest, false)
        } else {
            continue;
        };
        let label = clean(label);
        if label.is_empty() {
            continue;
        }
        // A leading `# Title` that matches the note name becomes the root itself.
        if heading && level == 1 && nodes.len() == 1 && label.eq_ignore_ascii_case(title) {
            nodes[0].offset = line_offset;
            stack.push((1, 0));
            continue;
        }
        while stack.len() > 1 && stack.last().unwrap().0 >= level {
            stack.pop();
        }
        let parent = stack.last().unwrap().1;
        let i = nodes.len();
        nodes.push(MNode {
            label,
            offset: line_offset,
            heading,
            depth: nodes[parent].depth + 1,
            children: vec![],
            pos: Pos2::ZERO,
            w: 0.0,
        });
        nodes[parent].children.push(i);
        stack.push((level, i));
    }
    nodes
}

fn list_item(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    let rest = if b.len() >= 2 && matches!(b[0], b'-' | b'*' | b'+') && b[1] == b' ' {
        &s[2..]
    } else {
        let d = b.iter().take_while(|c| c.is_ascii_digit()).count();
        if d > 0 && b.len() > d + 1 && matches!(b[d], b'.' | b')') && b[d + 1] == b' ' {
            &s[d + 2..]
        } else {
            return None;
        }
    };
    Some(rest.strip_prefix("[ ] ").or_else(|| rest.strip_prefix("[x] ")).unwrap_or(rest))
}

/// Strip inline markdown so labels read as plain text.
fn clean(s: &str) -> String {
    let mut out = String::new();
    let mut last = 0;
    for (a, b) in crate::vault::wikilink_spans(s) {
        out.push_str(&s[last..a]);
        let inner = &s[a + 2..b - 2];
        out.push_str(inner.split_once('|').map_or(inner, |(_, x)| x));
        last = b;
    }
    out.push_str(&s[last..]);
    let out = out.replace("**", "").replace("__", "").replace(['`', '*'], "").replace("~~", "");
    let out = out.trim();
    if out.chars().count() > 60 {
        format!("{}…", out.chars().take(59).collect::<String>())
    } else {
        out.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_heading_merges_into_root() {
        let n = parse("Note", "# Note\n## A\n- a\n");
        let labels: Vec<_> = n.iter().map(|n| (n.label.as_str(), n.depth)).collect();
        assert_eq!(labels, vec![("Note", 0), ("A", 1), ("a", 2)]);
    }

    #[test]
    fn builds_tree() {
        let t = "# A\n- a1\n  - a2\n## B\ntext\n# C\n";
        let n = parse("Note", t);
        let labels: Vec<_> = n.iter().map(|n| (n.label.as_str(), n.depth)).collect();
        assert_eq!(labels, vec![("Note", 0), ("A", 1), ("a1", 2), ("a2", 3), ("B", 2), ("C", 1)]);
        assert_eq!(n[1].children, vec![2, 4]);
    }
}
