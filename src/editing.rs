//! The editor's right-click menu and the `/` block menu. The text changes themselves are in
//! `compose.rs`; this file is the UI around them.

use crate::compose::{self, BLOCKS, Block, Op};
use crate::theme::th;
use crate::{App, editor};
use egui::text::{CCursor, CCursorRange, Galley};
use egui::text_edit::TextEditState;
use egui::{Button, Frame, Id, Key, Order, Pos2, Response, RichText, ScrollArea, Sense, Ui, ViewportCommand, pos2, vec2};

/// The open `/` menu: where the `/` is, where the caret was last, the highlighted row.
pub struct Slash {
    at: usize,
    to: usize,
    sel: usize,
}

/// Formatting commands: (command id, menu label, what it does).
pub const FORMATS: &[(&str, &str, Op)] = &[
    ("edit.bold", "Bold", Op::Wrap("**", "**")),
    ("edit.italic", "Italic", Op::Wrap("*", "*")),
    ("edit.strike", "Strikethrough", Op::Wrap("~~", "~~")),
    ("edit.code", "Inline code", Op::Wrap("`", "`")),
    ("edit.link", "Link", Op::Link),
];

const LINE_KINDS: &[(&str, &str)] = &[
    ("Plain text", ""),
    ("Heading 1", "# "),
    ("Heading 2", "## "),
    ("Heading 3", "### "),
    ("Bullet list", "- "),
    ("Numbered list", "1. "),
    ("To-do", "- [ ] "),
    ("Quote", "> "),
];

enum Act {
    Cut,
    Copy,
    Paste,
    SelectAll,
    Op(Op),
    Insert(&'static Block),
    OpenLink(String),
}

/// What the editor's `TextEdit` produced this frame.
pub struct Shown {
    pub resp: Response,
    pub galley: std::sync::Arc<Galley>,
    pub galley_pos: Pos2,
    pub cursor: Option<CCursorRange>,
    pub changed: bool,
}

impl App {
    /// Keys the open `/` menu uses. Call before the editor runs, so it doesn't see them.
    pub(crate) fn slash_keys(&self, ui: &mut Ui, id: Id) -> Option<Key> {
        if self.slash.is_none() || !ui.memory(|m| m.has_focus(id)) {
            return None;
        }
        ui.input_mut(|i| {
            [Key::ArrowDown, Key::ArrowUp, Key::Enter, Key::Tab, Key::Escape]
                .into_iter()
                .find(|k| i.consume_key(egui::Modifiers::NONE, *k))
        })
    }

    /// Select `a..b` in the editor and give it the keyboard; `edited` marks the note changed.
    fn select(&mut self, ui: &Ui, id: Id, (a, b): (usize, usize), edited: bool) {
        let ctx = ui.ctx();
        let mut st = TextEditState::load(ctx, id).unwrap_or_default();
        st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
        st.store(ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
        self.editor_sel = (a, b);
        if edited {
            self.dirty = true;
            self.last_edit = ui.input(|i| i.time);
        }
        ctx.request_repaint();
    }

    /// The selection as it was before the menu opened, within the text.
    fn sel(&self) -> (usize, usize) {
        let n = self.text.chars().count();
        let (a, b) = self.editor_sel;
        (a.min(b).min(n), a.max(b).min(n))
    }

    pub(crate) fn editor_tools(&mut self, ui: &mut Ui, id: Id, s: Shown, key: Option<Key>) {
        let menu_open = s.resp.context_menu_opened();
        self.editor_focused = s.cursor.is_some();
        if let Some(r) = s.cursor
            && !menu_open
        {
            self.editor_sel = (r.primary.index.0, r.secondary.index.0);
        }

        // A shortcut asked for a formatting change.
        if let Some(op) = self.edit_op.take() {
            let cur = self.sel();
            let sel = compose::apply(&mut self.text, cur, op);
            self.select(ui, id, sel, true);
        }
        if std::mem::take(&mut self.insert_slash) {
            let c = self.sel().1;
            let b = self.text.char_indices().nth(c).map_or(self.text.len(), |(b, _)| b);
            self.text.insert(b, '/');
            self.slash = Some(Slash { at: c, to: c + 1, sel: 0 });
            self.select(ui, id, (c + 1, c + 1), true);
            return;
        }

        if s.resp.secondary_clicked() {
            self.menu_link = s.resp.interact_pointer_pos().and_then(|p| {
                let cc = s.galley.cursor_from_pos(p - s.galley_pos);
                let byte = self.text.char_indices().nth(cc.index.0).map_or(self.text.len(), |(b, _)| b);
                editor::wikilink_at(&self.text, byte)
            });
        }
        self.context_menu(ui, id, &s.resp);
        self.slash_menu(ui, id, &s, key, menu_open);
    }

    fn context_menu(&mut self, ui: &mut Ui, id: Id, resp: &Response) {
        let (a, b) = self.sel();
        let has_sel = a != b;
        let labels: Vec<String> = FORMATS.iter().map(|f| self.keys.label(f.0)).collect();
        let link = self.menu_link.clone();
        let mut act = None;
        resp.context_menu(|ui| {
            ui.set_min_width(210.0);
            let item = |ui: &mut Ui, label: &str, keys: &str, on: bool| {
                ui.add_enabled(on, Button::new(label).shortcut_text(RichText::new(keys).color(th().muted))).clicked()
            };
            if let Some(l) = &link {
                if item(ui, &format!("Open {l}"), "", true) {
                    act = Some(Act::OpenLink(l.clone()));
                }
                ui.separator();
            }
            // egui's own clipboard keys, which aren't rebindable, so no hint here.
            if item(ui, "Cut", "", has_sel) {
                act = Some(Act::Cut);
            }
            if item(ui, "Copy", "", has_sel) {
                act = Some(Act::Copy);
            }
            if item(ui, "Paste", "", true) {
                act = Some(Act::Paste);
            }
            if item(ui, "Select all", "", true) {
                act = Some(Act::SelectAll);
            }
            ui.separator();
            for ((_, label, op), keys) in FORMATS.iter().zip(&labels) {
                if item(ui, label, keys, true) {
                    act = Some(Act::Op(*op));
                }
            }
            ui.separator();
            ui.menu_button("Turn into", |ui| {
                for (label, p) in LINE_KINDS {
                    if ui.button(*label).clicked() {
                        act = Some(Act::Op(Op::Line(p)));
                    }
                }
            });
            ui.menu_button("Insert", |ui| {
                for blk in BLOCKS {
                    if ui.button(blk.name).clicked() {
                        act = Some(Act::Insert(blk));
                    }
                }
            });
        });
        let Some(act) = act else { return };
        let byte = |t: &str, c: usize| t.char_indices().nth(c).map_or(t.len(), |(b, _)| b);
        let (sa, sb) = (byte(&self.text, a), byte(&self.text, b));
        match act {
            Act::Copy => {
                ui.ctx().copy_text(self.text[sa..sb].to_string());
                self.select(ui, id, (a, b), false);
            }
            Act::Cut => {
                ui.ctx().copy_text(self.text[sa..sb].to_string());
                self.text.replace_range(sa..sb, "");
                self.select(ui, id, (a, a), true);
            }
            Act::Paste => {
                // The pasted text arrives next frame, to the focused editor, over the selection.
                self.select(ui, id, (a, b), false);
                ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste);
            }
            Act::SelectAll => {
                let n = self.text.chars().count();
                self.select(ui, id, (0, n), false);
            }
            Act::Op(op) => {
                let sel = compose::apply(&mut self.text, (a, b), op);
                self.select(ui, id, sel, true);
            }
            Act::Insert(blk) => {
                let sel = compose::insert_block(&mut self.text, (a, b), blk, compose::now());
                self.select(ui, id, sel, true);
            }
            Act::OpenLink(l) => self.open_link(&l),
        }
    }

    fn slash_menu(&mut self, ui: &mut Ui, id: Id, s: &Shown, key: Option<Key>, menu_open: bool) {
        let caret = s.cursor.filter(|r| r.primary == r.secondary).map(|r| r.primary.index.0);
        // Typing a `/` at the start of a word opens it.
        if s.changed
            && self.slash.is_none()
            && let Some(c) = caret
            && c > 0
            && compose::opens_menu(&self.text, c - 1)
        {
            self.slash = Some(Slash { at: c - 1, to: c, sel: 0 });
        }
        let Some(sl) = &mut self.slash else { return };
        if let Some(c) = caret {
            sl.to = c;
        }
        let query = compose::slash_query(&self.text, sl.to, sl.at);
        let Some(query) = query.filter(|_| !menu_open && (caret.is_some() || key.is_none())) else {
            self.slash = None;
            return;
        };
        let items = compose::matches(&query);
        if items.is_empty() && query.ends_with(' ') {
            self.slash = None;
            return;
        }
        let n = items.len();
        let mut pick = None;
        match key {
            Some(Key::ArrowDown) if n > 0 => sl.sel = (sl.sel + 1) % n,
            Some(Key::ArrowUp) if n > 0 => sl.sel = (sl.sel + n - 1) % n,
            Some(Key::Enter | Key::Tab) if n > 0 => pick = Some(sl.sel.min(n - 1)),
            Some(Key::Escape) => {
                self.slash = None;
                return;
            }
            Some(k @ (Key::Enter | Key::Tab)) => {
                // Nothing to pick: let the key do what it normally does.
                let to = sl.to;
                self.slash = None;
                let b = self.text.char_indices().nth(to).map_or(self.text.len(), |(b, _)| b);
                self.text.insert(b, if k == Key::Enter { '\n' } else { '\t' });
                self.select(ui, id, (to + 1, to + 1), true);
                return;
            }
            _ => {}
        }
        sl.sel = sl.sel.min(n.saturating_sub(1));
        let (at, to, mut sel) = (sl.at, sl.to, sl.sel);
        let nav = matches!(key, Some(Key::ArrowDown | Key::ArrowUp));

        // Below the `/`, or above it when there's no room.
        let r = s.galley.pos_from_cursor(CCursor::new(at)).translate(s.galley_pos.to_vec2());
        let row_h = 28.0;
        let h = n.clamp(1, 8) as f32 * row_h + 14.0;
        let screen = ui.ctx().content_rect();
        let pos = if r.bottom() + 6.0 + h > screen.bottom() - 8.0 {
            pos2(r.left(), r.top() - 6.0 - h)
        } else {
            pos2(r.left(), r.bottom() + 6.0)
        };
        let area = egui::Area::new(id.with("slash-menu")).order(Order::Foreground).fixed_pos(pos).show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).inner_margin(6).show(ui, |ui| {
                ui.set_width(240.0);
                if items.is_empty() {
                    ui.label(RichText::new("No matching blocks").color(th().muted));
                    return;
                }
                ScrollArea::vertical().max_height(8.0 * row_h).show(ui, |ui| {
                    for (i, blk) in items.iter().enumerate() {
                        let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                        if row.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                            sel = i;
                        }
                        let on = i == sel;
                        if on {
                            ui.painter().rect_filled(rect, 5.0, th().selected);
                            if nav {
                                row.scroll_to_me(None);
                            }
                        }
                        let font = egui::FontId::proportional(13.5);
                        let mid = rect.left_center() + vec2(10.0, 0.0);
                        ui.painter().text(mid, egui::Align2::LEFT_CENTER, blk.name, font.clone(), if on { th().bright } else { th().text });
                        let hint = blk.snippet.lines().next().unwrap_or("").replace(['\u{1}', '\u{2}'], "");
                        let hint = hint.replace("{date}", "date").replace("{time}", "time");
                        ui.painter().text(
                            rect.right_center() - vec2(10.0, 0.0),
                            egui::Align2::RIGHT_CENTER,
                            hint.trim(),
                            egui::FontId::monospace(12.0),
                            th().muted,
                        );
                        if row.clicked() {
                            pick = Some(i);
                        }
                    }
                });
            });
        });
        if let Some(sl) = &mut self.slash {
            sl.sel = sel;
        }
        // A click anywhere else closes it (a click in the text also moves the caret away).
        let pressed = ui.input(|i| i.pointer.any_pressed());
        if pick.is_none() && pressed && !area.response.contains_pointer() {
            self.slash = None;
        }
        if let Some(i) = pick {
            self.slash = None;
            let sel = compose::insert_block(&mut self.text, (at, to), items[i], compose::now());
            self.select(ui, id, sel, true);
        }
    }
}
