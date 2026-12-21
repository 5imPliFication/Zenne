//! Conflict resolution screen: when a pull stops on notes changed on both sides, each
//! conflicting block is shown side by side and resolved with one click (yours,
//! incoming, both, or a hand edit). The result is written back and staged with git.

use crate::git::Op;
use crate::theme::*;
use crate::{App, primary_button};
use egui::{Button, Color32, CornerRadius, FontId, Frame, Layout, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, vec2};
use std::path::{Path, PathBuf};


#[derive(Clone, Copy, PartialEq)]
pub enum Pick {
    Open,
    Mine,
    Incoming,
    MineFirst,
    IncomingFirst,
    Custom,
}

pub struct Clash {
    pub mine: String,
    pub incoming: String,
    pub pick: Pick,
    pub custom: String,
}

pub enum Part {
    Same(String),
    Clash(Clash),
}

/// Split a file with git conflict markers into shared text and clashes. `ours_is_mine`
/// is false during a rebase, where git calls the upstream side "ours".
pub fn parse(text: &str, ours_is_mine: bool) -> Vec<Part> {
    #[derive(PartialEq)]
    enum S {
        Same,
        Ours,
        Base,
        Theirs,
    }
    let marker = |l: &str, m: &str| {
        l.strip_prefix(m).is_some_and(|r| r.is_empty() || r.starts_with([' ', '\n', '\r']))
    };
    let (mut parts, mut same, mut ours, mut theirs) = (Vec::new(), String::new(), String::new(), String::new());
    let mut state = S::Same;
    for line in text.split_inclusive('\n') {
        match state {
            S::Same if marker(line, "<<<<<<<") => {
                if !same.is_empty() {
                    parts.push(Part::Same(std::mem::take(&mut same)));
                }
                state = S::Ours;
            }
            S::Same => same.push_str(line),
            S::Ours | S::Base if marker(line, "=======") => state = S::Theirs,
            S::Ours if marker(line, "|||||||") => state = S::Base,
            S::Ours => ours.push_str(line),
            S::Base => {}
            S::Theirs if marker(line, ">>>>>>>") => {
                let (o, t) = (std::mem::take(&mut ours), std::mem::take(&mut theirs));
                let (mine, incoming) = if ours_is_mine { (o, t) } else { (t, o) };
                parts.push(Part::Clash(Clash { mine, incoming, pick: Pick::Open, custom: String::new() }));
                state = S::Same;
            }
            S::Theirs => theirs.push_str(line),
        }
    }
    if state != S::Same {
        // Unterminated markers: don't guess, let the user fix it in the editor.
        return vec![Part::Same(text.to_string())];
    }
    if !same.is_empty() {
        parts.push(Part::Same(same));
    }
    parts
}

fn join(a: &str, b: &str) -> String {
    let mut s = a.to_string();
    if !s.is_empty() && !s.ends_with('\n') && !b.is_empty() {
        s.push('\n');
    }
    s.push_str(b);
    s
}

impl Clash {
    fn result(&self) -> Option<String> {
        Some(match self.pick {
            Pick::Open => return None,
            Pick::Mine => self.mine.clone(),
            Pick::Incoming => self.incoming.clone(),
            Pick::MineFirst => join(&self.mine, &self.incoming),
            Pick::IncomingFirst => join(&self.incoming, &self.mine),
            Pick::Custom => self.custom.clone(),
        })
    }
}

/// The resolved file, or None while any clash is still open.
pub fn merge(parts: &[Part]) -> Option<String> {
    let mut out = String::new();
    for p in parts {
        match p {
            Part::Same(s) => out.push_str(s),
            Part::Clash(c) => out.push_str(&c.result()?),
        }
    }
    Some(out)
}

#[derive(Default)]
pub struct Resolver {
    pub file: Option<PathBuf>,
    pub parts: Vec<Part>,
    pub exists: bool,
}

impl Resolver {
    fn load(&mut self, file: &Path, op: Option<Op>) {
        let text = std::fs::read_to_string(file);
        self.exists = text.is_ok();
        self.parts = parse(&text.unwrap_or_default(), op != Some(Op::Rebase));
        self.file = Some(file.to_path_buf());
    }

    fn clashes(&self) -> usize {
        self.parts.iter().filter(|p| matches!(p, Part::Clash(_))).count()
    }
}

enum Act {
    Select(PathBuf),
    Resolve(PathBuf, Option<String>),
    Delete(PathBuf),
    Edit(PathBuf),
    Continue,
    Abort,
    Close,
}

impl App {
    pub(crate) fn conflicts_screen(&mut self, ui: &mut Ui) {
        let root = self.root();
        let Some(g) = &self.git else { return };
        let busy = g.busy.is_some();
        let op = g.status.op;
        let files: Vec<PathBuf> = g.status.conflicts().cloned().collect();
        let message = g.message.clone();

        // Keep a file selected while any remain.
        let keep = self.resolver.file.as_ref().filter(|f| files.contains(f)).cloned();
        match (keep, files.first()) {
            (Some(_), _) => {}
            (None, Some(f)) => self.resolver.load(f, op),
            (None, None) => self.resolver = Default::default(),
        }

        let mut act = None;
        let (mine, incoming) = ("Yours", "Incoming");
        Frame::new().inner_margin(egui::Margin::symmetric(28, 22)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Resolve conflicts").size(22.0).color(th().bright));
                    let sub = match (op, files.len()) {
                        (None, 0) => "No conflicts. Everything is in sync.".to_string(),
                        (Some(_), 0) => "All conflicts are resolved. Finish the pull to complete it.".to_string(),
                        (_, n) => format!(
                            "The last pull changed {n} {} that you also edited. Choose what to keep in each block.",
                            if n == 1 { "note" } else { "notes" }
                        ),
                    };
                    ui.label(RichText::new(sub).color(th().body));
                });
                ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                    if op.is_some() {
                        let done = ui
                            .add_enabled(!busy && files.is_empty(), primary_button("Finish pull"))
                            .on_disabled_hover_text("Resolve every file first");
                        if done.clicked() {
                            act = Some(Act::Continue);
                        }
                        let abort = Button::new(RichText::new("Abort pull").color(th().red)).frame(false);
                        if ui.add_enabled(!busy, abort).on_hover_text("Undo the pull and keep your notes as they were").clicked() {
                            act = Some(Act::Abort);
                        }
                    } else if ui.add(primary_button("Close")).clicked() {
                        act = Some(Act::Close);
                    }
                    if busy {
                        ui.spinner();
                    }
                });
            });
            if let Some((ok, text)) = &message {
                ui.add_space(4.0);
                ui.label(RichText::new(text).size(12.5).color(if *ok { th().accent_text } else { th().red }));
            }
            ui.add_space(14.0);
            ui.separator();
            ui.add_space(10.0);
            if files.is_empty() {
                return;
            }

            ui.horizontal_top(|ui| {
                // File list.
                ui.vertical(|ui| {
                    ui.set_width(220.0);
                    ui.label(RichText::new(format!("Files  {}", files.len())).size(12.5).color(th().muted));
                    ui.add_space(4.0);
                    for f in &files {
                        let rel = f.strip_prefix(&root).unwrap_or(f).with_extension("");
                        let sel = self.resolver.file.as_ref() == Some(f);
                        let (rect, resp) = ui.allocate_exact_size(vec2(220.0, 28.0), Sense::click());
                        if sel {
                            ui.painter().rect_filled(rect, 6, selected());
                        } else if resp.hovered() {
                            ui.painter().rect_filled(rect, 6, hover());
                        }
                        ui.painter().with_clip_rect(rect.shrink(4.0)).text(
                            rect.left_center() + vec2(10.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            rel.to_string_lossy(),
                            FontId::proportional(13.5),
                            if sel { th().bright } else { th().text },
                        );
                        if resp.clicked() && !sel {
                            act = Some(Act::Select(f.clone()));
                        }
                    }
                });
                ui.add_space(18.0);
                ui.vertical(|ui| self.resolver_view(ui, busy, mine, incoming, &mut act));
            });
        });

        let Some(act) = act else { return };
        match act {
            Act::Select(f) => self.resolver.load(&f, op),
            Act::Edit(f) => {
                self.conflicts_open = false;
                self.open_note(f);
                self.set_view(crate::View::Edit);
            }
            Act::Resolve(f, text) => {
                self.save();
                if let Some(t) = &text {
                    if let Err(e) = std::fs::write(&f, t) {
                        self.error = Some(format!("Couldn't write {}: {e}", f.display()));
                        return;
                    }
                    if self.current.as_ref() == Some(&f) {
                        self.text = t.clone();
                        self.dirty = false;
                    }
                    self.search.update(&f, t);
                }
                if let Some(g) = &mut self.git {
                    g.resolve(&f, true);
                }
                self.resolver.file = None;
            }
            Act::Delete(f) => {
                self.save();
                if self.current.as_ref() == Some(&f) {
                    self.current = None;
                    self.text.clear();
                }
                if let Some(g) = &mut self.git {
                    g.resolve(&f, false);
                }
                self.resolver.file = None;
            }
            Act::Continue => {
                self.save();
                if let Some(g) = &mut self.git {
                    g.continue_op();
                }
            }
            Act::Abort => {
                self.save();
                if let Some(g) = &mut self.git {
                    g.abort_op();
                }
            }
            Act::Close => self.conflicts_open = false,
        }
    }

    fn resolver_view(&mut self, ui: &mut Ui, busy: bool, mine: &str, incoming: &str, act: &mut Option<Act>) {
        let Some(file) = self.resolver.file.clone() else { return };
        let r = &mut self.resolver;
        let total = r.clashes();
        let open = r.parts.iter().filter(|p| matches!(p, Part::Clash(c) if c.pick == Pick::Open)).count();

        let quiet = |s: &str| Button::new(RichText::new(s).size(13.0).color(th().secondary)).min_size(vec2(0.0, 30.0));
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(crate::vault::note_name(&file)).size(16.0).color(th().bright));
                if total > 0 {
                    ui.label(RichText::new(format!("{} of {total} resolved", total - open)).size(12.5).color(th().body));
                }
            });
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                let merged = if total == 0 { None } else { merge(&r.parts) };
                let can = !busy && (total == 0 && r.exists || merged.is_some());
                if ui
                    .add_enabled(can, primary_button("Mark resolved"))
                    .on_disabled_hover_text("Pick a side for every block first")
                    .clicked()
                {
                    *act = Some(Act::Resolve(file.clone(), merged));
                }
                if r.exists
                    && ui
                        .add(quiet("Open in editor"))
                        .on_hover_text("Fix the conflict markers by hand, then come back")
                        .clicked()
                {
                    *act = Some(Act::Edit(file.clone()));
                }
            });
        });
        if total > 0 {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Take every block from").size(12.5).color(th().muted));
                if ui.add(quiet(mine)).clicked() {
                    set_all(&mut r.parts, Pick::Mine);
                }
                if ui.add(quiet(incoming)).clicked() {
                    set_all(&mut r.parts, Pick::Incoming);
                }
            });
        }
        ui.add_space(10.0);

        if total == 0 {
            let text = if r.exists {
                "This note has no conflict markers left: one side deleted it or it was already fixed by hand. Keep it as it is, or delete it."
            } else {
                "This note was deleted on one side and changed on the other."
            };
            ui.label(RichText::new(text).color(th().body));
            ui.add_space(8.0);
            if ui.add_enabled(!busy, Button::new(RichText::new("Delete note").color(th().red))).clicked() {
                *act = Some(Act::Delete(file));
            }
            return;
        }

        ScrollArea::vertical().id_salt("conflict-scroll").auto_shrink(false).show(ui, |ui| {
            let mut n = 0;
            let last = r.parts.len().saturating_sub(1);
            for (i, part) in r.parts.iter_mut().enumerate() {
                match part {
                    Part::Same(s) => context(ui, s, i == 0, i == last),
                    Part::Clash(c) => {
                        n += 1;
                        clash(ui, c, n, total, mine, incoming);
                    }
                }
            }
            ui.add_space(60.0);
        });
    }
}

fn set_all(parts: &mut [Part], pick: Pick) {
    for p in parts {
        if let Part::Clash(c) = p {
            c.pick = pick;
        }
    }
}

fn mono(s: &str, color: Color32) -> RichText {
    RichText::new(s.trim_end_matches('\n')).font(FontId::monospace(12.5)).color(color)
}

/// Unchanged text between clashes, trimmed to a few lines of context.
fn context(ui: &mut Ui, s: &str, first: bool, last: bool) {
    const KEEP: usize = 3;
    let lines: Vec<&str> = s.lines().collect();
    let head = if first { 0 } else { KEEP };
    let tail = if last { 0 } else { KEEP };
    if lines.len() <= head + tail + 1 {
        ui.label(mono(s, th().muted));
        return;
    }
    if head > 0 {
        ui.label(mono(&lines[..head].join("\n"), th().muted));
    }
    let hidden = lines.len() - head - tail;
    ui.label(RichText::new(format!("…  {hidden} unchanged lines")).size(12.0).color(th().strong));
    if tail > 0 {
        ui.label(mono(&lines[lines.len() - tail..].join("\n"), th().muted));
    }
}

fn clash(ui: &mut Ui, c: &mut Clash, n: usize, total: usize, mine: &str, incoming: &str) {
    ui.add_space(6.0);
    let stroke = if c.pick == Pick::Open { Stroke::new(1.0, th().red.gamma_multiply(0.6)) } else { Stroke::new(1.0, line()) };
    Frame::new().stroke(stroke).corner_radius(CornerRadius::same(10)).inner_margin(14).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Conflict {n} of {total}")).size(12.5).color(th().muted));
            if c.pick != Pick::Open {
                ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(Button::new(RichText::new("Change").size(12.5).color(th().accent_text)).frame(false)).clicked() {
                        c.pick = Pick::Open;
                    }
                });
            }
        });
        ui.add_space(6.0);

        if c.pick == Pick::Open {
            let sides = [(mine, Pick::Mine), (incoming, Pick::Incoming)];
            ui.columns(2, |cols| {
                for (ui, ((label, _), text)) in cols.iter_mut().zip(sides.iter().zip([&c.mine, &c.incoming])) {
                    ui.label(RichText::new(*label).size(12.5).color(th().secondary));
                    side(ui, text);
                }
            });
            ui.add_space(6.0);
            // Buttons in their own row so they line up whatever the text heights.
            ui.columns(2, |cols| {
                for (ui, (label, pick)) in cols.iter_mut().zip(sides) {
                    if ui.add(Button::new(RichText::new(format!("Use {}", label.to_lowercase())).color(th().text))).clicked() {
                        c.pick = pick;
                    }
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let small = |s: &str| Button::new(RichText::new(s).size(12.5).color(th().body)).frame(false);
                if ui.add(small(&format!("Both, {} first", mine.to_lowercase()))).clicked() {
                    c.pick = Pick::MineFirst;
                }
                if ui.add(small(&format!("Both, {} first", incoming.to_lowercase()))).clicked() {
                    c.pick = Pick::IncomingFirst;
                }
                if ui.add(small("Write my own")).clicked() {
                    c.custom = join(&c.mine, &c.incoming);
                    c.pick = Pick::Custom;
                }
            });
            return;
        }

        let what = match c.pick {
            Pick::Mine => format!("Keeping {}", mine.to_lowercase()),
            Pick::Incoming => format!("Keeping {}", incoming.to_lowercase()),
            Pick::MineFirst => format!("Keeping both, {} first", mine.to_lowercase()),
            Pick::IncomingFirst => format!("Keeping both, {} first", incoming.to_lowercase()),
            Pick::Custom => "Your version".into(),
            Pick::Open => unreachable!(),
        };
        ui.label(RichText::new(what).size(12.5).color(th().accent_text));
        ui.add_space(4.0);
        if c.pick == Pick::Custom {
            ui.add(
                TextEdit::multiline(&mut c.custom)
                    .font(FontId::monospace(12.5))
                    .desired_width(f32::INFINITY)
                    .desired_rows(3)
                    .margin(vec2(10.0, 8.0)),
            );
        } else {
            side(ui, &c.result().unwrap_or_default());
        }
    });
    ui.add_space(6.0);
}

fn side(ui: &mut Ui, text: &str) {
    Frame::new().fill(th().panel).corner_radius(CornerRadius::same(6)).inner_margin(10).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if text.is_empty() {
            ui.label(RichText::new("(nothing)").italics().color(th().muted));
        } else {
            ui.add(egui::Label::new(mono(text, th().text)).wrap());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "top\n<<<<<<< HEAD\nours\n||||||| base\nold\n=======\ntheirs\n>>>>>>> abc (msg)\nbottom\n";

    #[test]
    fn parses_and_merges() {
        let mut p = parse(FILE, true);
        assert_eq!(p.len(), 3);
        assert!(merge(&p).is_none());
        let Part::Clash(c) = &mut p[1] else { panic!() };
        assert_eq!((c.mine.as_str(), c.incoming.as_str()), ("ours\n", "theirs\n"));
        c.pick = Pick::IncomingFirst;
        assert_eq!(merge(&p).unwrap(), "top\ntheirs\nours\nbottom\n");
    }

    #[test]
    fn rebase_swaps_sides_and_rejects_broken_markers() {
        let p = parse(FILE, false);
        let Part::Clash(c) = &p[1] else { panic!() };
        assert_eq!(c.mine, "theirs\n");
        assert_eq!(parse("a\n<<<<<<< HEAD\nx\n", true).len(), 1);
        assert!(merge(&parse("no markers\n", true)).is_some());
    }
}
