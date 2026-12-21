//! App chrome around the editor: the activity rail and left sidebar (files, search),
//! the right sidebar (note view + outline, git), the centre header and the status bar.
//! Also the confirm step of the modal close rule (see `CLAUDE.md`).

use crate::theme::*;
use crate::vault::note_name;
use crate::{App, Dialog, View, conflict_red, plugins, primary_button, search, tree};
use egui::{
    Align, Align2, Button, Color32, Context, CornerRadius, FontId, Frame, Id, Key, Layout, Margin, Modal,
    Modifiers, Painter, Pos2, Rect, Response, RichText, ScrollArea, Sense, Shape, Stroke, TextEdit, Ui, pos2,
    vec2,
};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

#[derive(Clone, PartialEq)]
pub enum LeftTab {
    Files,
    Search,
    /// A plugin panel, by "plugin/panel" key.
    Plugin(String),
}

#[derive(Clone, PartialEq)]
pub enum RightTab {
    Note,
    Git,
    Plugin(String),
}

#[derive(Clone, Copy, PartialEq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    Theme,
    Keys,
    Git,
    Plugins,
}

/// State of the settings window's pages.
#[derive(Default)]
pub struct SettingsUi {
    pub tab: SettingsTab,
    /// Command whose new key is being recorded.
    pub recording: Option<String>,
    pub key_filter: String,
    /// Text pasted into "Import theme".
    pub import: Option<String>,
    /// The vault repository's identity and remote: (as read, as edited). Saved on Done.
    pub repo: Option<(crate::git::RepoConfig, crate::git::RepoConfig)>,
}

/// Which modal is asking "discard unsaved changes?".
#[derive(Clone, Copy, PartialEq)]
pub enum Confirm {
    Dialog,
    Settings,
}

#[derive(Default)]
pub struct SearchUi {
    pub query: String,
    pub sel: usize,
    /// Query the results belong to; None forces a re-run.
    pub ran: Option<String>,
    pub results: Option<search::Results>,
    pub micros: u128,
    pub focus: bool,
}

/// Headings of the open note: (level, title, char offset). Cached by text hash.
#[derive(Default)]
pub struct Outline {
    key: u64,
    pub items: Vec<(usize, String, usize)>,
}

impl Outline {
    fn update(&mut self, text: &str) {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut h);
        let key = h.finish();
        if key == self.key {
            return;
        }
        self.key = key;
        self.items.clear();
        let (mut chars, mut fence) = (0, false);
        for line in text.split_inclusive('\n') {
            let t = line.trim_start();
            if t.starts_with("```") {
                fence = !fence;
            }
            let hashes = t.bytes().take_while(|b| *b == b'#').count();
            if !fence && (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
                self.items.push((hashes, t[hashes..].trim().to_string(), chars));
            }
            chars += line.chars().count();
        }
    }
}

// ---------------------------------------------------------------- icons

#[derive(Clone, Copy, PartialEq)]
enum Icon {
    Files,
    Search,
    Graph,
    MindMap,
    Settings,
    RightPanel,
}

/// Small line icons drawn with the painter, so they match the UI at any scale and need
/// no icon font.
fn paint_icon(p: &Painter, c: Pos2, icon: Icon, color: Color32) {
    let s = Stroke::new(1.4, color);
    let at = |x: f32, y: f32| c + vec2(x, y);
    match icon {
        Icon::Files => {
            let pts = vec![at(-8.0, -6.0), at(-3.0, -6.0), at(-1.0, -4.0), at(8.0, -4.0), at(8.0, 6.0), at(-8.0, 6.0)];
            p.add(Shape::closed_line(pts, s));
        }
        Icon::Search => {
            p.circle_stroke(at(-1.5, -1.5), 5.5, s);
            p.line_segment([at(2.6, 2.6), at(7.5, 7.5)], s);
        }
        Icon::Graph => {
            let pts = [at(-6.5, 4.5), at(0.0, -6.5), at(7.0, 2.5)];
            p.line_segment([pts[0], pts[1]], s);
            p.line_segment([pts[1], pts[2]], s);
            p.line_segment([pts[0], pts[2]], s);
            for q in pts {
                p.circle_filled(q, 2.4, color);
            }
        }
        Icon::MindMap => {
            let root = at(-6.5, 0.0);
            for y in [-6.0, 0.0, 6.0] {
                let leaf = at(6.5, y);
                p.add(Shape::line(vec![root, at(-1.0, 0.0), at(1.5, y), leaf], s));
                p.circle_filled(leaf, 1.8, color);
            }
            p.circle_filled(root, 2.4, color);
        }
        Icon::Settings => {
            p.circle_stroke(c, 3.2, s);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c + d * 5.6, c + d * 8.0], Stroke::new(1.8, color));
            }
            p.circle_stroke(c, 5.6, s);
        }
        Icon::RightPanel => {
            let r = Rect::from_center_size(c, vec2(16.0, 12.0));
            p.rect_stroke(r, 2.0, s, egui::StrokeKind::Middle);
            p.line_segment([pos2(r.right() - 5.5, r.top()), pos2(r.right() - 5.5, r.bottom())], s);
        }
    }
}

fn icon_button(ui: &mut Ui, icon: Icon, active: bool, enabled: bool, size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let hovered = enabled && resp.hovered();
    if active {
        ui.painter().rect_filled(rect, CornerRadius::same(8), selected());
    } else if hovered {
        ui.painter().rect_filled(rect, CornerRadius::same(8), hover());
    }
    let color = match (enabled, active, hovered) {
        (false, _, _) => th().strong,
        (_, true, _) => th().bright,
        (_, _, true) => th().text,
        _ => th().muted,
    };
    paint_icon(ui.painter(), rect.center(), icon, color);
    if enabled { resp } else { resp.on_hover_cursor(egui::CursorIcon::Default) }
}

/// Open a file or folder in the system's default app.
pub(crate) fn open_external(p: &std::path::Path) {
    let _ = std::fs::create_dir_all(p.parent().unwrap_or(p)).ok();
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = std::process::Command::new(opener).arg(p).spawn();
}

/// Rail button for plugin panels: the plugin's icon text (an emoji or a letter or two).
/// Falls back to the first letter of `title` when the fonts can't draw `text`.
fn text_icon_button(ui: &mut Ui, text: &str, title: &str, active: bool, size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    if active {
        ui.painter().rect_filled(rect, CornerRadius::same(8), selected());
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(8), hover());
    }
    let color = if active { th().bright } else if resp.hovered() { th().text } else { th().muted };
    let font = FontId::proportional(15.0);
    let mut t: String = text.chars().take(2).collect();
    if t.trim().is_empty() || !ui.fonts_mut(|f| f.has_glyphs(&font, &t)) {
        t = title.chars().take(1).collect::<String>().to_uppercase();
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, t, font, color);
    resp
}

/// Pill used for small two-way switches (Edit / Preview, Note / Git).
fn pill(ui: &mut Ui, label: &str, on: bool) -> Response {
    ui.add(
        Button::new(RichText::new(label).size(13.0).color(if on { th().bright } else { th().body }))
            .fill(if on { selected() } else { Color32::TRANSPARENT })
            .corner_radius(CornerRadius::same(6))
            .min_size(vec2(0.0, 26.0)),
    )
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.5).color(th().muted));
}

pub(crate) fn hairline(ui: &mut Ui) {
    ui.add_space(8.0);
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, line());
    ui.add_space(8.0);
}

impl App {
    // ---------------------------------------------------------------- menu bar

    pub(crate) fn menu_bar(&mut self, ui: &mut Ui) {
        let mut run: Option<String> = None;
        let mut other: Option<&'static str> = None;
        let keys = &self.keys;
        let item = |ui: &mut Ui, id: &str, title: &str, enabled: bool, run: &mut Option<String>| {
            let b = Button::new(title).shortcut_text(RichText::new(keys.label(id)).color(th().muted));
            if ui.add_enabled(enabled, b).clicked() {
                *run = Some(id.to_string());
            }
        };
        let check = |ui: &mut Ui, id: &str, title: &str, on: bool, run: &mut Option<String>| {
            let b = Button::selectable(on, title).shortcut_text(RichText::new(keys.label(id)).color(th().muted));
            if ui.add(b).clicked() {
                *run = Some(id.to_string());
            }
        };
        let has_note = self.current.is_some();
        let zoom = (self.settings.ui_scale * 100.0).round();
        let s = &self.settings;
        let (left, right, status) = (s.left_open, s.right_open, s.status_bar);
        let cur_theme = s.theme.clone();
        let theme_names: Vec<String> = self.themes.iter().map(|t| t.name.clone()).collect();
        let mut pick_theme = None;
        let plugin_cmds = self.plugins.commands();
        // Checked items in a quiet grey, not the accent.
        let quiet = |ui: &mut Ui| {
            ui.visuals_mut().selection.bg_fill = th().selected;
            ui.visuals_mut().selection.stroke = Stroke::new(1.0, th().bright);
        };
        egui::MenuBar::new().ui(ui, |ui| {
            ui.spacing_mut().button_padding = vec2(8.0, 3.0);
            ui.style_mut().override_text_style = None;
            ui.menu_button(RichText::new("File").size(13.0).color(th().body), |ui| {
                quiet(ui);
                ui.set_min_width(230.0);
                item(ui, "note.new", "New note", true, &mut run);
                if ui.button("New folder").clicked() {
                    other = Some("new-folder");
                }
                item(ui, "note.quick-open", "Quick open…", true, &mut run);
                item(ui, "note.save", "Save", has_note, &mut run);
                ui.separator();
                if ui.button("Switch vault…").clicked() {
                    other = Some("switch-vault");
                }
                item(ui, "vault.rescan", "Rescan vault", true, &mut run);
                ui.separator();
                item(ui, "app.settings", "Settings…", true, &mut run);
                ui.separator();
                if ui.button("Quit").clicked() {
                    other = Some("quit");
                }
            });
            ui.menu_button(RichText::new("View").size(13.0).color(th().body), |ui| {
                quiet(ui);
                ui.set_min_width(250.0);
                item(ui, "view.zoom-in", "Zoom in", zoom < 200.0, &mut run);
                item(ui, "view.zoom-out", "Zoom out", zoom > 70.0, &mut run);
                item(ui, "view.zoom-reset", &format!("Actual size   ({zoom}%)"), zoom != 100.0, &mut run);
                ui.separator();
                check(ui, "view.toggle-left", "Left sidebar", left, &mut run);
                check(ui, "view.toggle-right", "Right sidebar", right, &mut run);
                check(ui, "view.toggle-status", "Status bar", status, &mut run);
                ui.separator();
                item(ui, "view.files", "Files", true, &mut run);
                item(ui, "vault.search", "Search", true, &mut run);
                item(ui, "view.git", "Git", true, &mut run);
                ui.separator();
                item(ui, "note.edit-preview", "Edit / preview", has_note, &mut run);
                item(ui, "view.graph", "Graph", true, &mut run);
                item(ui, "view.mind-map", "Mind map", has_note, &mut run);
                ui.separator();
                ui.menu_button("Theme", |ui| {
                    quiet(ui);
                    ui.set_min_width(180.0);
                    for n in &theme_names {
                        if ui.add(Button::selectable(*n == cur_theme, n.as_str())).clicked() {
                            pick_theme = Some(n.clone());
                        }
                    }
                    ui.separator();
                    if ui.button("Edit themes…").clicked() {
                        other = Some("themes");
                    }
                });
            });
            ui.menu_button(RichText::new("Plugins").size(13.0).color(th().body), |ui| {
                quiet(ui);
                ui.set_min_width(250.0);
                for (id, title, _) in &plugin_cmds {
                    item(ui, id, title, true, &mut run);
                }
                if plugin_cmds.is_empty() {
                    ui.label(RichText::new("No plugin commands").color(th().muted));
                }
                ui.separator();
                if ui.button("Manage plugins…").clicked() {
                    other = Some("plugins");
                }
            });
            ui.menu_button(RichText::new("Help").size(13.0).color(th().body), |ui| {
                quiet(ui);
                ui.set_min_width(200.0);
                if ui.button("Keyboard shortcuts…").clicked() {
                    other = Some("keys");
                }
                if ui.button("Plugin & theme guide").clicked() {
                    other = Some("docs");
                }
            });
        });
        if let Some(n) = pick_theme {
            self.set_theme(&n);
        }
        if let Some(id) = run {
            self.run_command(&id);
        }
        match other {
            Some("new-folder") => self.dialog = Dialog::NewFolder { dir: self.root(), name: String::new() },
            Some("switch-vault") => {
                self.save();
                self.close_file_view();
                self.vault = None;
            }
            Some("quit") => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close),
            Some("themes") => self.open_settings_at(SettingsTab::Theme),
            Some("plugins") => self.open_settings_at(SettingsTab::Plugins),
            Some("keys") => self.open_settings_at(SettingsTab::Keys),
            Some("docs") => open_external(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs")),
            _ => {}
        }
    }

    pub(crate) fn open_settings_at(&mut self, tab: SettingsTab) {
        self.open_settings();
        self.settings_ui.tab = tab;
    }

    // ---------------------------------------------------------------- rail

    pub(crate) fn rail(&mut self, ui: &mut Ui) {
        let rail = ui.max_rect();
        let has_note = self.current.is_some();
        let items = [
            (Icon::Files, "Files|view.files"),
            (Icon::Search, "Search|vault.search"),
            (Icon::Graph, "Graph|view.graph"),
            (Icon::MindMap, "Mind map|view.mind-map"),
        ];
        let tips: Vec<String> = items
            .iter()
            .map(|(_, t)| {
                let (name, id) = t.split_once('|').unwrap();
                match self.keys.label(id) {
                    k if k.is_empty() => name.to_string(),
                    k => format!("{name}   {k}"),
                }
            })
            .collect();
        let panels = self.plugins.panels(plugins::Side::Left);
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for ((icon, _), tip) in items.into_iter().zip(tips) {
                let active = match icon {
                    Icon::Files => self.settings.left_open && self.left_tab == LeftTab::Files,
                    Icon::Search => self.settings.left_open && self.left_tab == LeftTab::Search,
                    Icon::Graph => self.view == View::Graph && !self.conflicts_open,
                    _ => self.view == View::MindMap && !self.conflicts_open,
                };
                let enabled = icon != Icon::MindMap || has_note;
                let r = icon_button(ui, icon, active, enabled, 36.0).on_hover_text(tip);
                if active {
                    let bar = Rect::from_min_size(pos2(rail.left(), r.rect.center().y - 9.0), vec2(2.0, 18.0));
                    ui.painter().rect_filled(bar, 1.0, th().accent);
                }
                if enabled && r.clicked() {
                    match icon {
                        Icon::Files => self.toggle_left(LeftTab::Files),
                        Icon::Search => self.toggle_left(LeftTab::Search),
                        Icon::Graph => self.toggle_view(View::Graph),
                        _ => self.toggle_view(View::MindMap),
                    }
                }
            }
            // Plugin panels get a rail button with their icon text.
            for p in panels {
                let tab = LeftTab::Plugin(p.key.clone());
                let active = self.settings.left_open && self.left_tab == tab;
                let r = text_icon_button(ui, &p.icon, &p.title, active, 36.0).on_hover_text(&p.title);
                if active {
                    let bar = Rect::from_min_size(pos2(rail.left(), r.rect.center().y - 9.0), vec2(2.0, 18.0));
                    ui.painter().rect_filled(bar, 1.0, th().accent);
                }
                if r.clicked() {
                    self.toggle_left(tab);
                }
            }
        });
        ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
            ui.add_space(10.0);
            let tip = format!("Settings   {}", self.keys.label("app.settings"));
            if icon_button(ui, Icon::Settings, self.settings_open, true, 36.0).on_hover_text(tip).clicked() {
                self.open_settings();
            }
        });
    }

    pub(crate) fn toggle_left(&mut self, tab: LeftTab) {
        let search = tab == LeftTab::Search;
        if self.settings.left_open && self.left_tab == tab {
            self.settings.left_open = false;
        } else {
            self.settings.left_open = true;
            self.left_tab = tab;
        }
        if search && self.settings.left_open {
            self.search_ui.focus = true;
        }
    }

    pub(crate) fn toggle_right(&mut self, tab: RightTab) {
        if self.settings.right_open && self.right_tab == tab {
            self.settings.right_open = false;
        } else {
            self.settings.right_open = true;
            self.right_tab = tab;
        }
    }

    /// Show `v` in the centre, or go back to the note if it's already showing.
    pub(crate) fn toggle_view(&mut self, v: View) {
        self.conflicts_open = false;
        if v == View::MindMap {
            self.close_file_view();
        }
        if self.view == v {
            self.set_view(if v == View::Graph { self.doc_view } else { View::Edit });
        } else {
            self.set_view(v);
        }
    }

    // ---------------------------------------------------------------- left sidebar

    pub(crate) fn left_panel(&mut self, ui: &mut Ui) {
        match self.left_tab.clone() {
            LeftTab::Files => self.files_panel(ui),
            LeftTab::Search => self.search_panel(ui),
            LeftTab::Plugin(key) => self.plugin_panel(ui, &key, plugins::Side::Left),
        }
    }

    fn files_panel(&mut self, ui: &mut Ui) {
        let root = self.root();
        let mut actions = Vec::new();
        let mut switch_vault = false;
        let new_key = self.keys.label("note.new");
        ui.horizontal(|ui| {
            let name = self.vault.as_ref().map(|v| note_name(&v.root)).unwrap_or_default();
            if ui
                .add(Button::new(RichText::new(name).size(13.5).color(th().bright)).frame(false))
                .on_hover_text("Switch vault")
                .clicked()
            {
                switch_vault = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let small = |s: &str| Button::new(RichText::new(s).size(12.5).color(th().body)).frame(false);
                if ui.add(small("+ Folder")).clicked() {
                    actions.push(Some(tree::Action::NewFolder(root.clone())));
                }
                if ui.add(small("+ Note")).on_hover_text(&new_key).clicked() {
                    actions.push(Some(tree::Action::NewNote(root.clone())));
                }
            });
        });
        ui.add_space(6.0);
        let mut tree_actions = Vec::new();
        let mut rescan = false;
        ScrollArea::vertical().id_salt("files").auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            if let Some(v) = &self.vault {
                let changes: HashMap<PathBuf, char> =
                    self.git.as_ref().map(|g| g.status.changes.iter().cloned().collect()).unwrap_or_default();
                let active = self.file_view.as_ref().map(|f| f.path.as_path()).or(self.current.as_deref());
                tree::show(ui, &v.tree, &mut self.expanded, active, &changes, 0, &mut tree_actions);
                if v.tree.children.is_empty() {
                    ui.add_space(8.0);
                    ui.label(RichText::new("Empty vault. Click + Note to write your first note.").color(th().muted));
                }
            }
            // Empty space below the tree: drop target for the root and a context menu.
            let h = ui.available_height().max(48.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
            if resp.dnd_hover_payload::<PathBuf>().is_some() {
                ui.painter().rect_stroke(rect.shrink(2.0), CornerRadius::same(6), Stroke::new(1.0, th().accent), egui::StrokeKind::Inside);
            }
            if let Some(src) = resp.dnd_release_payload::<PathBuf>() {
                tree_actions.push(tree::Action::Move((*src).clone(), root.clone()));
            }
            resp.context_menu(|ui| {
                if ui.button("New note").clicked() {
                    tree_actions.push(tree::Action::NewNote(root.clone()));
                }
                if ui.button("New folder").clicked() {
                    tree_actions.push(tree::Action::NewFolder(root.clone()));
                }
                ui.separator();
                if ui.button("Rescan vault").clicked() {
                    rescan = true;
                }
            });
        });
        actions.extend(tree_actions.into_iter().map(Some));
        if rescan {
            actions.push(None);
        }
        if switch_vault {
            self.save();
            self.vault = None;
            return;
        }
        for a in actions {
            match a {
                None => self.rescan(),
                Some(tree::Action::Open(p)) => self.open_path(p),
                Some(tree::Action::NewNote(dir)) => self.dialog = Dialog::NewNote { dir, name: String::new() },
                Some(tree::Action::NewFolder(dir)) => self.dialog = Dialog::NewFolder { dir, name: String::new() },
                Some(tree::Action::Rename(path)) => {
                    let name = if path.is_file() {
                        note_name(&path)
                    } else {
                        path.file_name().unwrap_or_default().to_string_lossy().into_owned()
                    };
                    self.dialog = Dialog::Rename { path, name }
                }
                Some(tree::Action::Delete(path)) => self.dialog = Dialog::Delete { path },
                Some(tree::Action::Move(src, dir)) => self.move_into(&src, &dir),
            }
        }
    }

    fn search_panel(&mut self, ui: &mut Ui) {
        let root = self.root();
        const SHOWN: usize = 30;
        let st = &mut self.search_ui;

        if st.ran.as_deref() != Some(st.query.as_str())
            && let Some(index) = self.search.ready()
        {
            let t = std::time::Instant::now();
            let mut r = index.search(&st.query);
            st.micros = t.elapsed().as_micros();
            r.fill_snippets(SHOWN); // reads files: only for what's listed
            st.results = Some(r);
            st.ran = Some(st.query.clone());
            st.sel = 0;
        }

        heading(ui, "Search");
        ui.add_space(4.0);
        let field = ui.add(
            TextEdit::singleline(&mut st.query)
                .id(Id::unique("search-query"))
                .desired_width(f32::INFINITY)
                .margin(vec2(10.0, 7.0))
                .hint_text("Search all notes"),
        );
        if std::mem::take(&mut st.focus) {
            field.request_focus();
        }
        let n_hits = st.results.as_ref().map_or(0, |r| r.hits.len().min(SHOWN));
        let (mut down, mut up, mut enter) = (false, false, false);
        if field.has_focus() {
            (down, up) = ui.input_mut(|i| {
                (i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::ArrowUp))
            });
        }
        // Consume the Enter: the editor gets focus this same frame with the match
        // selected, and would otherwise receive it and replace the selection.
        if field.lost_focus() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            enter = true;
        }
        if down {
            st.sel = (st.sel + 1).min(n_hits.saturating_sub(1));
        }
        if up {
            st.sel = st.sel.saturating_sub(1);
        }

        ui.add_space(4.0);
        let status = match &st.results {
            _ if self.search.ready().is_none() => "Indexing notes…".to_string(),
            Some(r) if !st.query.trim().is_empty() => {
                let time = if st.micros < 1000 {
                    format!("{} µs", st.micros)
                } else {
                    format!("{:.1} ms", st.micros as f64 / 1000.0)
                };
                format!("{} {} · {time}", r.total, if r.total == 1 { "note" } else { "notes" })
            }
            _ => format!(
                "{} notes indexed · \"exact phrase\" · -exclude",
                self.search.ready().map_or(0, |i| i.len())
            ),
        };
        ui.label(RichText::new(status).size(12.0).color(th().muted));
        ui.add_space(6.0);

        let mut pick = enter.then_some(st.sel).filter(|&i| i < n_hits);
        let hits: &[search::Hit] = st.results.as_ref().map_or(&[], |r| &r.hits[..n_hits]);
        ScrollArea::vertical().id_salt("search-results").auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, h) in hits.iter().enumerate() {
                let rel = h.path.strip_prefix(&root).unwrap_or(&h.path).with_extension("");
                let folder = rel.parent().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                let is_sel = i == st.sel;
                let resp = Frame::new()
                    .inner_margin(Margin::symmetric(8, 6))
                    .corner_radius(CornerRadius::same(6))
                    .fill(if is_sel { selected() } else { Color32::TRANSPARENT })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(note_name(&h.path)).size(13.5).color(if is_sel { th().bright } else { th().text }));
                            if !folder.is_empty() {
                                ui.label(RichText::new(folder).size(11.5).color(th().muted));
                            }
                        });
                        if let Some(sn) = &h.snippet {
                            ui.add(egui::Label::new(snippet_job(sn)).wrap());
                        }
                    })
                    .response
                    .interact(Sense::click());
                if is_sel && (down || up) {
                    resp.scroll_to_me(None);
                }
                if resp.clicked() {
                    pick = Some(i);
                }
            }
            if hits.is_empty() && !st.query.trim().is_empty() && self.search.ready().is_some() {
                ui.label(RichText::new("No notes match.").color(th().body));
            }
        });

        if let Some(i) = pick {
            st.sel = i;
            let h = &hits[i];
            let (path, at) = (h.path.clone(), h.snippet.as_ref().map(|s| s.at));
            self.open_note(path);
            self.set_view(View::Edit);
            if let Some(at) = at.filter(|a| a.1 > 0) {
                self.jump = Some(at);
            }
        }
    }

    // ---------------------------------------------------------------- right sidebar

    pub(crate) fn right_panel(&mut self, ui: &mut Ui) {
        let changes = self.git.as_ref().map_or(0, |g| g.status.changes.len());
        ui.horizontal(|ui| {
            if pill(ui, "Note", self.right_tab == RightTab::Note).clicked() {
                self.right_tab = RightTab::Note;
            }
            let git = if changes > 0 { format!("Git · {changes}") } else { "Git".into() };
            if pill(ui, &git, self.right_tab == RightTab::Git).on_hover_text(self.keys.label("view.git")).clicked() {
                self.right_tab = RightTab::Git;
            }
            for p in self.plugins.panels(plugins::Side::Right) {
                let tab = RightTab::Plugin(p.key);
                if pill(ui, &p.title, self.right_tab == tab).clicked() {
                    self.right_tab = tab;
                }
            }
        });
        hairline(ui);
        match self.right_tab.clone() {
            RightTab::Note => self.note_tab(ui),
            RightTab::Git => self.git_panel(ui),
            RightTab::Plugin(key) => self.plugin_panel(ui, &key, plugins::Side::Right),
        }
    }

    fn plugin_panel(&mut self, ui: &mut Ui, key: &str, side: plugins::Side) {
        if side == plugins::Side::Left
            && let Some(p) = self.plugins.panels(side).into_iter().find(|p| p.key == key)
        {
            heading(ui, &p.title);
            ui.add_space(4.0);
        }
        self.sync_host();
        let key = key.to_string();
        ui.vertical(|ui| self.plugins.draw_panel(&key, ui));
    }

    fn note_tab(&mut self, ui: &mut Ui) {
        if self.current.is_none() {
            ui.label(RichText::new("No note open.").color(th().muted));
            return;
        }
        heading(ui, "View");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for (v, label) in [(View::Edit, "Edit"), (View::Preview, "Preview")] {
                let on = self.view == v && !self.conflicts_open && self.file_view.is_none();
                if pill(ui, label, on).on_hover_text(self.keys.label("note.edit-preview")).clicked() {
                    self.conflicts_open = false;
                    self.close_file_view();
                    self.set_view(v);
                }
            }
        });

        hairline(ui);
        heading(ui, "Outline");
        ui.add_space(4.0);
        self.outline.update(&self.text);
        let mut jump = None;
        ScrollArea::vertical().id_salt("outline").max_height(ui.available_height() - 90.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            if self.outline.items.is_empty() {
                ui.label(RichText::new("No headings yet. Lines starting with # appear here.").size(12.5).color(th().muted));
            }
            let min = self.outline.items.iter().map(|i| i.0).min().unwrap_or(1);
            for (level, title, off) in &self.outline.items {
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(rect, 6, hover());
                }
                let x = rect.left() + 8.0 + (level - min) as f32 * 12.0;
                ui.painter().with_clip_rect(rect).text(
                    pos2(x, rect.center().y),
                    Align2::LEFT_CENTER,
                    title,
                    FontId::proportional(13.0),
                    if *level == min { th().text } else { th().secondary },
                );
                if resp.clicked() {
                    jump = Some(*off);
                }
            }
        });
        if let Some(off) = jump {
            self.conflicts_open = false;
            self.close_file_view();
            self.set_view(View::Edit);
            self.jump = Some((off, off));
        }

        hairline(ui);
        heading(ui, "Info");
        ui.add_space(4.0);
        let words = self.text.split_whitespace().count();
        let links = self.current.as_ref().and_then(|c| self.vault.as_ref()?.links.get(c)).map_or(0, Vec::len);
        for (k, v) in [("Words", words), ("Characters", self.text.chars().count()), ("Links", links)] {
            ui.horizontal(|ui| {
                ui.label(RichText::new(k).size(12.5).color(th().body));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(v.to_string()).size(12.5).color(th().secondary));
                });
            });
        }
    }

    // ---------------------------------------------------------------- centre header & status bar

    pub(crate) fn center_header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            let title = if self.conflicts_open {
                Some(("".to_string(), "Resolve conflicts".to_string()))
            } else if self.view == View::Graph {
                Some(("".to_string(), "Graph".to_string()))
            } else if let Some(f) = &self.file_view {
                let rel = f.path.strip_prefix(self.root()).unwrap_or(&f.path);
                let folder = rel.parent().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                let name = self.plugins.view_title(f).unwrap_or_else(|| rel.file_name().unwrap_or_default().to_string_lossy().into_owned());
                Some((folder, name))
            } else {
                self.current.as_ref().map(|c| {
                    let rel = c.strip_prefix(self.root()).unwrap_or(c).with_extension("");
                    let folder = rel.parent().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                    (folder, note_name(c))
                })
            };
            if let Some((folder, name)) = title {
                if !folder.is_empty() {
                    ui.label(RichText::new(format!("{folder}  /")).size(13.5).color(th().muted));
                }
                ui.label(RichText::new(name).size(13.5).color(th().text));
                if self.dirty && self.file_view.is_none() {
                    ui.label(RichText::new("•").color(th().accent)).on_hover_text("Unsaved changes");
                }
                if self.view == View::MindMap && !self.conflicts_open {
                    ui.label(RichText::new("mind map").size(12.5).color(th().muted));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, Icon::RightPanel, self.settings.right_open, true, 28.0)
                    .on_hover_text(format!("Right sidebar   {}", self.keys.label("view.toggle-right")))
                    .clicked()
                {
                    self.settings.right_open = !self.settings.right_open;
                }
            });
        });
    }

    pub(crate) fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let small = |s: String, c: Color32| Button::new(RichText::new(s).size(12.0).color(c)).frame(false);
            if let Some(g) = &self.git
                && g.status.repo
            {
                let (branch, n) = (g.status.branch.clone(), g.status.changes.len());
                let conflicts = g.status.conflicts().count();
                let op = g.status.op.is_some();
                let label = if n > 0 { format!("{branch} · {n} changed") } else { branch };
                if ui.add(small(label, th().body)).on_hover_text("Git").clicked() {
                    self.settings.right_open = true;
                    self.right_tab = RightTab::Git;
                }
                if (conflicts > 0 || op)
                    && ui
                        .add(small(
                            if conflicts > 0 { format!("{conflicts} in conflict") } else { "Pull unfinished".into() },
                            conflict_red(),
                        ))
                        .clicked()
                {
                    self.conflicts_open = true;
                }
                if let Some(b) = &g.busy {
                    ui.label(RichText::new(format!("{b}…")).size(12.0).color(th().muted));
                }
            }
            if let Some(e) = &self.error {
                let r = ui.add(Button::new(RichText::new(e).size(12.0).color(th().red)).frame(false)).on_hover_text("Click to dismiss");
                if r.clicked() {
                    self.error = None;
                }
            } else if let Some((n, _)) = &self.notice {
                ui.label(RichText::new(n).size(12.0).color(th().accent_text));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for s in self.plugins.statuses() {
                    ui.label(RichText::new(s).size(12.0).color(th().muted));
                }
                if self.current.is_some() && self.file_view.is_none() {
                    let words = self.text.split_whitespace().count();
                    let state = if self.dirty { "editing" } else { "saved" };
                    ui.label(RichText::new(format!("{words} words · {state}")).size(12.0).color(th().muted));
                }
                if self.search.building() && self.search.ready().is_none() {
                    ui.label(RichText::new("indexing…").size(12.0).color(th().muted));
                }
            });
        });
    }

    // ---------------------------------------------------------------- modal close rule

    /// "Discard unsaved changes?" over the modal that was dismissed by a click outside it
    /// (or Escape) while it held changes.
    pub(crate) fn confirm_window(&mut self, ctx: &Context) {
        let Some(which) = self.confirm else { return };
        let what = match which {
            Confirm::Dialog => "What you typed in this dialog will be lost.",
            Confirm::Settings => "Your settings changes haven't been saved.",
        };
        #[derive(PartialEq)]
        enum A {
            Keep,
            Discard,
            Save,
        }
        let mut answer = None;
        // A higher layer order than other modals: interacting with the modal underneath
        // (e.g. dragging a slider) would otherwise raise it above this one.
        let id = Id::unique("confirm-discard");
        let area = Modal::default_area(id).order(egui::Order::Tooltip);
        let resp = Modal::new(id).area(area).frame(crate::dialog_frame()).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.label(RichText::new("Discard changes?").size(16.0).color(th().bright));
            ui.add_space(6.0);
            ui.label(RichText::new(what).color(th().body));
            ui.add_space(14.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if which == Confirm::Settings && ui.add(primary_button("Save")).clicked() {
                    answer = Some(A::Save);
                }
                let discard = Button::new(RichText::new("Discard").color(conflict_red())).min_size(vec2(0.0, 34.0));
                if ui.add(discard).clicked() {
                    answer = Some(A::Discard);
                }
                if ui.add(Button::new(RichText::new("Keep editing").color(th().secondary)).frame(false)).clicked() {
                    answer = Some(A::Keep);
                }
            });
        });
        // Clicking outside the confirm itself means "keep editing".
        if answer.is_none() && resp.should_close() {
            answer = Some(A::Keep);
        }
        let Some(a) = answer else { return };
        self.confirm = None;
        match (which, a) {
            (_, A::Keep) => {}
            (Confirm::Dialog, _) => self.dialog = Dialog::None,
            (Confirm::Settings, A::Save) => self.close_settings(true),
            (Confirm::Settings, A::Discard) => self.close_settings(false),
        }
    }
}

/// Snippet text with matched words marked.
fn snippet_job(sn: &search::Snippet) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let plain = TextFormat { font_id: FontId::proportional(12.5), color: th().body, ..Default::default() };
    let mark = TextFormat {
        color: th().bright,
        background: alpha(th().accent, 50),
        ..plain.clone()
    };
    let mut job = LayoutJob::default();
    let mut last = 0;
    for &(a, b) in &sn.marks {
        job.append(&sn.text[last..a], 0.0, plain.clone());
        job.append(&sn.text[a..b], 0.0, mark.clone());
        last = b;
    }
    job.append(&sn.text[last..], 0.0, plain);
    job
}
