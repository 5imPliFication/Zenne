mod code;
mod compose;
mod editing;
mod conflict;
mod editor;
mod fonts;
mod git;
mod graph;
mod keys;
mod mindmap;
mod panels;
mod plugins;
mod prefs;
mod search;
mod settings;
mod shell;
mod theme;
mod tree;
mod vault;

use eframe::egui;
use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use egui::{
    Align, Button, CentralPanel, Color32, Context, CornerRadius, Frame, Id, Key, Layout, Margin, Modal,
    Modifiers, OutputCommand, Panel, RichText, ScrollArea, Sense, TextEdit, Ui, vec2,
};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use theme::*;
use vault::{Vault, note_name, sanitize, unique_path};

const AUTOSAVE_SECS: f64 = 0.8;

fn main() -> eframe::Result {
    let arg = std::env::args().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Zenne")
            .with_app_id("zenne")
            .with_inner_size([1240.0, 800.0])
            .with_min_inner_size([640.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Zenne",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(arg, cc.egui_ctx.clone())))),
    )
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum View {
    Edit,
    Preview,
    MindMap,
    Graph,
}

enum Dialog {
    None,
    NewNote { dir: PathBuf, name: String },
    NewFolder { dir: PathBuf, name: String },
    Rename { path: PathBuf, name: String },
    Delete { path: PathBuf },
}

struct Switcher {
    query: String,
    sel: usize,
}

struct App {
    vault: Option<Vault>,
    path_input: String,
    error: Option<String>,
    expanded: HashSet<PathBuf>,
    current: Option<PathBuf>,
    text: String,
    dirty: bool,
    last_edit: f64,
    view: View,
    /// Last note view, restored when leaving the graph.
    doc_view: View,
    hl: editor::Highlighter,
    /// Editor selection (char indices) as of the last frame the editor had focus.
    editor_sel: (usize, usize),
    editor_focused: bool,
    /// A formatting command waiting for the editor.
    edit_op: Option<compose::Op>,
    /// "Insert block" was asked for: type a `/` at the caret.
    insert_slash: bool,
    slash: Option<editing::Slash>,
    /// The [[link]] under the pointer when the editor's menu was opened.
    menu_link: Option<String>,
    md: CommonMarkCache,
    graph: graph::Graph,
    graph_stale: bool,
    mindmap: mindmap::MindMap,
    dialog: Dialog,
    switcher: Option<Switcher>,
    /// Char range to select in the editor on the next frame.
    jump: Option<(usize, usize)>,
    focus_editor: bool,
    ctx: Context,
    settings: settings::Settings,
    settings_open: bool,
    fonts_catalog: Option<Vec<fonts::Family>>,
    fonts_rx: Option<std::sync::mpsc::Receiver<Vec<fonts::Family>>>,
    font_filter: String,
    git: Option<git::Git>,
    last_autosync: f64,
    /// The diff shown in the git panel needs reloading.
    diff_stale: bool,
    search: search::Search,
    search_ui: shell::SearchUi,
    left_tab: shell::LeftTab,
    right_tab: shell::RightTab,
    outline: shell::Outline,
    /// Modal waiting on "discard unsaved changes?".
    confirm: Option<shell::Confirm>,
    /// Settings as they were when the window opened; edits are a draft until Done.
    settings_before: Option<settings::Settings>,
    resolver: conflict::Resolver,
    conflicts_open: bool,
    /// Conflict count last frame, to open the conflicts screen when a pull creates some.
    seen_conflicts: usize,
    keys: keys::Keymap,
    themes: Vec<theme::Theme>,
    plugins: plugins::Plugins,
    /// A non-note file shown in the centre by a plugin.
    file_view: Option<plugins::FileView>,
    /// Short message in the status bar: (text, time shown).
    notice: Option<(String, f64)>,
    settings_ui: shell::SettingsUi,
    /// Theme list and key map as they were when Settings opened (drafts, like settings).
    themes_before: Option<Vec<theme::Theme>>,
    keys_before: Option<keys::Keymap>,
    /// Layout last written to disk, to save View menu changes.
    saved_layout: (bool, bool, bool, String),
}

fn config_file() -> Option<PathBuf> {
    settings::config_dir().map(|d| d.join("last_vault"))
}

impl App {
    fn new(arg: Option<PathBuf>, ctx: Context) -> Self {
        let settings = settings::Settings::load();
        fonts::install(&ctx, &settings);
        // Zoom keys are rebindable commands here, not egui's built-in ones.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let themes = theme::load_all();
        let palette = themes.iter().find(|t| t.name == settings.theme).unwrap_or(&themes[0]).palette;
        theme::apply(&ctx, &palette);
        let saved_layout = (settings.left_open, settings.right_open, settings.status_bar, settings.theme.clone());
        let plugins = plugins::Plugins::new(ctx.clone());
        let remembered = config_file()
            .and_then(|f| fs::read_to_string(f).ok())
            .map(|s| PathBuf::from(s.trim()))
            .filter(|p| p.is_dir());
        let default_input = std::env::var("HOME").map(|h| format!("{h}/Notes")).unwrap_or_default();
        let search = search::Search::new(ctx.clone());
        let mut app = App {
            vault: None,
            path_input: default_input,
            error: None,
            expanded: HashSet::new(),
            current: None,
            text: String::new(),
            dirty: false,
            last_edit: 0.0,
            view: View::Edit,
            doc_view: View::Edit,
            hl: Default::default(),
            editor_sel: (0, 0),
            editor_focused: false,
            edit_op: None,
            insert_slash: false,
            slash: None,
            menu_link: None,
            md: CommonMarkCache::default(),
            graph: Default::default(),
            graph_stale: true,
            mindmap: Default::default(),
            dialog: Dialog::None,
            switcher: None,
            jump: None,
            focus_editor: false,
            ctx,
            settings,
            settings_open: false,
            fonts_catalog: None,
            fonts_rx: None,
            font_filter: String::new(),
            git: None,
            last_autosync: 0.0,
            diff_stale: true,
            search,
            search_ui: Default::default(),
            left_tab: shell::LeftTab::Files,
            right_tab: shell::RightTab::Note,
            outline: Default::default(),
            confirm: None,
            settings_before: None,
            resolver: Default::default(),
            conflicts_open: false,
            seen_conflicts: 0,
            keys: keys::Keymap::load(),
            themes,
            plugins,
            file_view: None,
            notice: None,
            settings_ui: Default::default(),
            themes_before: None,
            keys_before: None,
            saved_layout,
        };
        app.plugins_changed();
        if let Some(p) = arg.or(remembered) {
            app.open_vault(p);
        }
        app
    }

    // ---------------------------------------------------------------- vault & files

    fn open_vault(&mut self, path: PathBuf) {
        match Vault::open(path) {
            Ok(v) => {
                if let Some(f) = config_file() {
                    let _ = fs::create_dir_all(f.parent().unwrap());
                    let _ = fs::write(f, v.root.to_string_lossy().as_bytes());
                }
                self.path_input = v.root.to_string_lossy().into_owned();
                self.git = self.settings.git.enabled.then(|| git::Git::new(v.root.clone(), self.ctx.clone(), self.settings.git.clone()));
                self.vault = Some(v);
                self.close_file_view();
                self.plugins_changed();
                self.plugins.emit("vault", &self.path_input.clone());
                self.current = None;
                self.text.clear();
                self.dirty = false;
                self.expanded.clear();
                self.graph = Default::default();
                self.graph_stale = true;
                self.error = None;
                self.search = search::Search::new(self.ctx.clone());
                self.search_ui = Default::default();
                self.resolver = Default::default();
                self.conflicts_open = false;
                self.seen_conflicts = 0;
                self.sync_search();
            }
            Err(e) => self.error = Some(format!("Couldn't open vault: {e}")),
        }
    }

    fn root(&self) -> PathBuf {
        self.vault.as_ref().map(|v| v.root.clone()).unwrap_or_default()
    }

    fn sync_search(&mut self) {
        if let Some(v) = &self.vault {
            self.search.sync(v.notes_sorted());
        }
    }

    fn rescan(&mut self) {
        if let Some(v) = &mut self.vault {
            v.rescan();
        }
        self.sync_search();
        self.graph_stale = true;
        self.diff_stale = true;
        if let Some(g) = &self.git {
            g.refresh();
        }
    }

    fn save(&mut self) {
        if !self.dirty {
            return;
        }
        let Some(path) = self.current.clone() else { return };
        match fs::write(&path, &self.text) {
            Ok(()) => {
                self.dirty = false;
                if let Some(v) = &mut self.vault {
                    v.update_links(&path, &self.text);
                }
                self.search.update(&path, &self.text);
                self.sync_host();
                self.plugins.emit("save", &path.to_string_lossy());
                self.graph_stale = true;
                self.diff_stale = true;
                if let Some(g) = &self.git {
                    g.refresh();
                }
            }
            Err(e) => self.error = Some(format!("Couldn't save {}: {e}", path.display())),
        }
    }

    fn open_note(&mut self, path: PathBuf) {
        self.save();
        match fs::read_to_string(&path) {
            Ok(t) => {
                self.text = t;
                self.dirty = false;
                // Reveal the note in the tree.
                let root = self.root();
                let mut dir = path.parent();
                while let Some(d) = dir.filter(|d| d.starts_with(&root) && *d != root) {
                    self.expanded.insert(d.to_path_buf());
                    dir = d.parent();
                }
                self.current = Some(path.clone());
                self.conflicts_open = false;
                self.close_file_view();
                self.sync_host();
                self.plugins.emit("open", &path.to_string_lossy());
                if self.view == View::Graph {
                    self.view = self.doc_view;
                }
            }
            Err(e) => self.error = Some(format!("Couldn't open {}: {e}", path.display())),
        }
    }

    /// Follow a [[wikilink]]; creates the note in the vault root if it doesn't exist.
    fn open_link(&mut self, name: &str) {
        let found = self.vault.as_ref().and_then(|v| v.resolve(name));
        let file = self.vault.as_ref().and_then(|v| v.find_file(name.trim())).filter(|p| !vault::is_note(p));
        match found {
            Some(p) => self.open_note(p),
            None if file.is_some() => self.open_path(file.unwrap()),
            None => self.create_note(&self.root(), name),
        }
    }

    fn create_note(&mut self, dir: &Path, name: &str) {
        let stem = sanitize(name);
        let stem = if stem.is_empty() { "Untitled".into() } else { stem };
        let path = unique_path(dir, &stem, "md");
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Err(e) = fs::write(&path, "") {
            self.error = Some(format!("Couldn't create note: {e}"));
            return;
        }
        self.rescan();
        self.expanded.insert(dir.to_path_buf());
        self.open_note(path);
        self.view = View::Edit;
        self.doc_view = View::Edit;
        self.focus_editor = true;
    }

    fn create_folder(&mut self, dir: &Path, name: &str) {
        let stem = sanitize(name);
        let path = unique_path(dir, if stem.is_empty() { "New folder" } else { &stem }, "");
        if let Err(e) = fs::create_dir_all(&path) {
            self.error = Some(format!("Couldn't create folder: {e}"));
            return;
        }
        self.expanded.insert(dir.to_path_buf());
        self.expanded.insert(path);
        self.rescan();
    }

    /// Move or rename `from` to `to`, keeping the open note and expanded folders in sync.
    fn relocate(&mut self, from: &Path, to: PathBuf) -> bool {
        if to.exists() {
            self.error = Some(format!("{} already exists", to.display()));
            return false;
        }
        self.save();
        if let Err(e) = fs::rename(from, &to) {
            self.error = Some(format!("Couldn't move: {e}"));
            return false;
        }
        let remap = |p: &Path| p.strip_prefix(from).ok().map(|rel| to.join(rel));
        if let Some(new) = self.current.as_deref().and_then(remap) {
            self.current = Some(new);
        }
        self.expanded = self.expanded.iter().map(|p| remap(p).unwrap_or_else(|| p.clone())).collect();
        self.rescan();
        true
    }

    fn rename(&mut self, path: &Path, name: &str) {
        let name = sanitize(name);
        if name.is_empty() {
            return;
        }
        let is_note = path.is_file() && vault::is_note(path);
        let to = match path.extension() {
            Some(ext) if path.is_file() => path.with_file_name(format!("{name}.{}", ext.to_string_lossy())),
            _ => path.with_file_name(&name),
        };
        if to == path {
            return;
        }
        let old = note_name(path);
        if self.relocate(path, to) && is_note {
            // Update [[Old]] links across the vault, like Obsidian does.
            let changed = self.vault.as_ref().map(|v| v.rename_links(&old, &name)).unwrap_or_default();
            if self.current.as_ref().is_some_and(|c| changed.contains(c))
                && let Some(c) = self.current.clone()
            {
                self.text = fs::read_to_string(&c).unwrap_or_default();
            }
            self.rescan();
        }
    }

    fn trash(&mut self, path: &Path) {
        let trash = self.root().join(".trash");
        let _ = fs::create_dir_all(&trash);
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = path.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let to = unique_path(&trash, &stem, &ext);
        if self.current.as_ref().is_some_and(|c| c.starts_with(path)) {
            self.dirty = false;
            self.current = None;
            self.text.clear();
        }
        if let Err(e) = fs::rename(path, to) {
            self.error = Some(format!("Couldn't move to trash: {e}"));
        }
        self.rescan();
    }

    fn move_into(&mut self, src: &Path, dir: &Path) {
        if dir.starts_with(src) || src.parent() == Some(dir) {
            return;
        }
        if let Some(name) = src.file_name() {
            self.relocate(src, dir.join(name));
        }
    }

    fn new_note_dir(&self) -> PathBuf {
        self.current
            .as_ref()
            .and_then(|c| c.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| self.root())
    }

    // ---------------------------------------------------------------- UI

    fn welcome(&mut self, ui: &mut Ui) {
        CentralPanel::default().frame(Frame::new().fill(th().bg)).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.28).max(40.0));
                ui.label(RichText::new("Zenne").size(40.0).color(th().bright));
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Open a folder of markdown notes, or name a new one to start a vault.")
                        .size(15.0)
                        .color(th().body),
                );
                ui.add_space(28.0);
                ui.allocate_ui(vec2(460.0, 40.0), |ui| {
                    ui.horizontal(|ui| {
                        let r = ui.add(
                            TextEdit::singleline(&mut self.path_input)
                                .desired_width(330.0)
                                .margin(vec2(10.0, 8.0))
                                .hint_text("/path/to/vault"),
                        );
                        let go = ui.add(primary_button("Open vault")).clicked()
                            || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                        if go {
                            let p = expand_home(self.path_input.trim());
                            self.open_vault(p);
                        }
                    });
                });
                if let Some(e) = &self.error {
                    ui.add_space(12.0);
                    ui.label(RichText::new(e).color(ui.visuals().error_fg_color));
                }
            });
        });
    }

    fn shortcuts(&mut self, ui: &Ui) {
        let ids: Vec<String> = self.command_list().into_iter().map(|c| c.0).collect();
        for (id, k) in self.keys.bound(ids.iter().map(String::as_str)) {
            if ui.input_mut(|i| i.consume_shortcut(&k)) {
                self.run_command(&id);
            }
        }
    }

    /// Every command: (id, title), built-in then plugin ones.
    pub(crate) fn command_list(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = keys::BUILTIN.iter().map(|b| (b.0.to_string(), b.1.to_string())).collect();
        v.extend(self.plugins.commands().into_iter().map(|c| (c.0, c.1)));
        v
    }

    pub(crate) fn run_command(&mut self, id: &str) {
        let has_note = self.current.is_some();
        match id {
            "note.new" => self.dialog = Dialog::NewNote { dir: self.new_note_dir(), name: String::new() },
            "note.quick-open" => self.switcher = Some(Switcher { query: String::new(), sel: 0 }),
            "note.save" => self.save(),
            "note.edit-preview" if has_note => {
                self.conflicts_open = false;
                self.close_file_view();
                self.set_view(if self.view == View::Edit { View::Preview } else { View::Edit });
            }
            "vault.search" => self.open_search(),
            "vault.rescan" => self.rescan(),
            "view.files" => self.toggle_left(shell::LeftTab::Files),
            "view.git" => self.toggle_right(shell::RightTab::Git),
            "view.toggle-left" => self.settings.left_open = !self.settings.left_open,
            "view.toggle-right" => self.settings.right_open = !self.settings.right_open,
            "view.toggle-status" => self.settings.status_bar = !self.settings.status_bar,
            "view.graph" => self.toggle_view(View::Graph),
            "view.mind-map" if has_note => self.toggle_view(View::MindMap),
            "view.zoom-in" => self.zoom(0.1),
            "view.zoom-out" => self.zoom(-0.1),
            "view.zoom-reset" => self.zoom(0.0),
            "app.settings" => self.open_settings(),
            "edit.blocks" if self.editor_focused => self.insert_slash = true,
            _ if id.starts_with("edit.") && self.editor_focused => {
                self.edit_op = editing::FORMATS.iter().find(|f| f.0 == id).map(|f| f.2);
            }
            _ if id.starts_with("plugin.") => {
                self.sync_host();
                if let Some(e) = self.plugins.run_command(id) {
                    self.error = Some(format!("Plugin command failed: {e}"));
                }
            }
            _ => {}
        }
    }

    /// Change the zoom by `step`; 0 resets it. Saved like the other layout choices.
    fn zoom(&mut self, step: f32) {
        let z = if step == 0.0 { 1.0 } else { ((self.settings.ui_scale + step) * 20.0).round() / 20.0 };
        self.settings.ui_scale = z.clamp(0.7, 2.0);
        self.ctx.set_zoom_factor(self.settings.ui_scale);
        self.settings.save();
    }

    /// Plugins were loaded, reloaded or switched off: refresh what depends on them.
    pub(crate) fn plugins_changed(&mut self) {
        self.keys.plugin_defaults =
            self.plugins.commands().into_iter().map(|(id, _, k)| (id, k.as_deref().and_then(keys::parse))).collect();
        let exts = self.plugins.extensions();
        if let Some(v) = &mut self.vault {
            v.set_extra(exts);
        }
        if let shell::LeftTab::Plugin(key) = &self.left_tab
            && !self.plugins.panels(plugins::Side::Left).iter().any(|p| &p.key == key)
        {
            self.left_tab = shell::LeftTab::Files;
        }
        if let shell::RightTab::Plugin(key) = &self.right_tab
            && !self.plugins.panels(plugins::Side::Right).iter().any(|p| &p.key == key)
        {
            self.right_tab = shell::RightTab::Note;
        }
    }

    /// Give plugins the current vault, note and text.
    pub(crate) fn sync_host(&mut self) {
        let mut h = self.plugins.host.borrow_mut();
        let vault = self.vault.as_ref().map(|v| v.root.clone());
        if h.vault != vault {
            h.vault = vault;
        }
        if h.note != self.current {
            h.note = self.current.clone();
        }
        if h.text != self.text {
            h.text.clone_from(&self.text);
        }
    }

    /// Apply what plugins asked for during this frame.
    fn plugin_requests(&mut self) {
        let reqs = std::mem::take(&mut self.plugins.host.borrow_mut().requests);
        for r in reqs {
            match r {
                plugins::Request::SetText(t) if self.current.is_some() => {
                    self.text = t;
                    self.dirty = true;
                    self.last_edit = self.ctx.input(|i| i.time);
                }
                plugins::Request::Insert(t) if self.current.is_some() => {
                    let id = Id::unique("editor").with(&self.current);
                    let at = TextEditState::load(&self.ctx, id)
                        .and_then(|s| s.cursor.char_range())
                        .map_or(self.text.chars().count(), |r| r.primary.index.into());
                    let byte = self.text.char_indices().nth(at).map_or(self.text.len(), |(b, _)| b);
                    self.text.insert_str(byte, &t);
                    self.dirty = true;
                    self.last_edit = self.ctx.input(|i| i.time);
                    let end = at + t.chars().count();
                    self.jump = Some((end, end));
                    self.set_view(View::Edit);
                }
                plugins::Request::Open(p) => self.open_path(p),
                plugins::Request::Notify(m) => self.notice = Some((m, self.ctx.input(|i| i.time))),
                _ => {}
            }
        }
    }

    /// Open a vault file: notes in the editor, other types with the plugin that handles them.
    pub(crate) fn open_path(&mut self, path: PathBuf) {
        if vault::is_note(&path) {
            self.open_note(path);
            return;
        }
        self.save();
        self.sync_host();
        match self.plugins.open(&path) {
            Some(Ok(v)) => {
                self.close_file_view();
                self.file_view = Some(v);
                self.conflicts_open = false;
                if self.view == View::Graph || self.view == View::MindMap {
                    self.view = self.doc_view;
                }
            }
            Some(Err(e)) => self.error = Some(format!("Couldn't open {}: {e}", note_name(&path))),
            None => self.error = Some(format!("No plugin opens .{} files", path.extension().unwrap_or_default().to_string_lossy())),
        }
    }

    pub(crate) fn close_file_view(&mut self) {
        if let Some(v) = self.file_view.take() {
            self.plugins.close_view(v);
        }
    }

    fn open_search(&mut self) {
        self.settings.left_open = true;
        self.left_tab = shell::LeftTab::Search;
        self.search_ui.focus = true;
    }

    fn set_view(&mut self, v: View) {
        self.view = v;
        if v != View::Graph {
            self.doc_view = v;
        }
        if v == View::Edit {
            self.focus_editor = true;
        }
    }

    fn main_view(&mut self, ui: &mut Ui) {
        if self.conflicts_open {
            self.conflicts_screen(ui);
            return;
        }
        if self.view == View::Graph {
            if self.graph_stale
                && let Some(v) = &self.vault
            {
                self.graph.rebuild(v);
                self.graph_stale = false;
            }
            match self.graph.show(ui, self.current.as_ref()) {
                Some(graph::GraphClick::Open(p)) => self.open_note(p),
                Some(graph::GraphClick::Create(name)) => self.open_link(&name),
                None => {}
            }
            return;
        }
        if let Some(v) = self.file_view.take() {
            self.sync_host();
            Frame::new().inner_margin(Margin::symmetric(16, 8)).show(ui, |ui| self.plugins.draw_view(&v, ui));
            // A plugin may have opened something else meanwhile.
            if self.file_view.is_none() {
                self.file_view = Some(v);
            } else {
                self.plugins.close_view(v);
            }
            return;
        }
        if self.current.is_none() {
            self.empty_state(ui);
            return;
        }
        match self.view {
            View::Edit => self.editor(ui),
            View::Preview => self.preview(ui),
            View::MindMap => {
                let title = self.current.as_deref().map(note_name).unwrap_or_default();
                if let Some(offset) = self.mindmap.show(ui, &title, &self.text) {
                    self.set_view(View::Edit);
                    self.jump = Some((offset, offset));
                }
            }
            View::Graph => unreachable!(),
        }
    }

    fn empty_state(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.32).max(30.0));
            ui.label(RichText::new("No note open").size(22.0).color(th().bright));
            ui.add_space(10.0);
            for (id, what) in [
                ("note.new", "new note"),
                ("note.quick-open", "quick open"),
                ("vault.search", "search all notes"),
                ("view.toggle-left", "toggle the left sidebar"),
                ("view.graph", "graph of the vault"),
                ("view.mind-map", "mind map of a note"),
            ] {
                let k = self.keys.label(id);
                if k.is_empty() {
                    continue;
                }
                ui.label(RichText::new(format!("{k}   {what}")).size(13.5).color(th().body));
            }
        });
    }

    /// Lay `add` out in a centred reading column inside a full-width scroll area.
    fn column(ui: &mut Ui, id: &str, width: f32, add: impl FnOnce(&mut Ui, f32)) {
        ScrollArea::vertical().id_salt(id).auto_shrink(false).show(ui, |ui| {
            let w = ui.available_width();
            let col = width.min(w - 48.0).max(200.0);
            let pad = ((w - col) / 2.0).max(16.0);
            ui.add_space(28.0);
            ui.horizontal_top(|ui| {
                ui.add_space(pad);
                ui.vertical(|ui| {
                    ui.set_width(col);
                    add(ui, col);
                });
            });
            ui.add_space(120.0);
        });
    }

    fn editor(&mut self, ui: &mut Ui) {
        let id = Id::unique("editor").with(&self.current);
        let ctx = ui.ctx().clone();
        let jump = self.jump.take();
        if let Some((a, b)) = jump {
            let mut state = TextEditState::load(&ctx, id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
            state.store(&ctx, id);
            self.focus_editor = true;
        }
        let focus = std::mem::take(&mut self.focus_editor);
        if focus {
            // Before the TextEdit runs: egui collapses the selection of an unfocused field.
            ctx.memory_mut(|m| m.request_focus(id));
        }
        let slash_key = self.slash_keys(ui, id);
        let (hl, text) = (&mut self.hl, &mut self.text);
        let size = self.settings.editor_size;
        let mut changed = false;
        let mut follow = None;
        let mut shown = None;
        Self::column(ui, "editor-scroll", self.settings.column, |ui, col| {
            let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
                let mut job = hl.job(buf.as_str(), size);
                job.wrap.max_width = wrap;
                ui.fonts_mut(|f| f.layout_job(job))
            };
            let min_h = (ui.ctx().content_rect().height() - 160.0).max(200.0);
            let out = TextEdit::multiline(text)
                .id(id)
                .frame(Frame::NONE)
                .margin(Margin::ZERO)
                .desired_width(col)
                .min_size(vec2(col, min_h))
                .lock_focus(true)
                .hint_text("Start writing…")
                .layouter(&mut layouter)
                .show(ui);
            let resp = &out.response.response;
            changed = resp.changed();
            if focus {
                resp.request_focus();
            }
            if let Some((off, _)) = jump {
                let r = out.galley.pos_from_cursor(CCursor::new(off)).translate(out.galley_pos.to_vec2());
                ui.scroll_to_rect(r.expand2(vec2(0.0, 60.0)), Some(Align::Center));
            }
            // Ctrl+click a [[wikilink]] to follow it.
            let (cmd, ptr) = ui.input(|i| (i.modifiers.command, i.pointer.hover_pos()));
            if cmd
                && let Some(p) = ptr.filter(|p| resp.rect.contains(*p))
            {
                let cc = out.galley.cursor_from_pos(p - out.galley_pos);
                let byte = text.char_indices().nth(cc.index.0).map_or(text.len(), |(b, _)| b);
                if let Some(target) = editor::wikilink_at(text, byte) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if resp.clicked() {
                        follow = Some(target);
                    }
                }
            }
            shown = Some(editing::Shown {
                resp: resp.clone(),
                galley: out.galley.clone(),
                galley_pos: out.galley_pos,
                cursor: out.cursor_range,
                changed,
            });
        });
        if changed {
            self.dirty = true;
            self.last_edit = ui.input(|i| i.time);
        }
        if let Some(t) = follow {
            self.open_link(&t);
            return;
        }
        if let Some(s) = shown {
            self.editor_tools(ui, id, s, slash_key);
        }
    }

    fn preview(&mut self, ui: &mut Ui) {
        let src = editor::preview_source(&self.text);
        let md = &mut self.md;
        Self::column(ui, "preview-scroll", self.settings.column, |ui, _| {
            CommonMarkViewer::new().show(ui, md, &src);
        });
        let mut link = None;
        ui.ctx().output_mut(|o| {
            o.commands.retain(|c| match c {
                OutputCommand::OpenUrl(u) if u.url.starts_with("vault:") => {
                    link = Some(u.url["vault:".len()..].to_string());
                    false
                }
                _ => true,
            })
        });
        if let Some(l) = link {
            self.open_link(&l);
        }
    }

    fn dialogs(&mut self, ctx: &Context) {
        let mut d = std::mem::replace(&mut self.dialog, Dialog::None);
        let trash_name = match &d {
            Dialog::Delete { path } => path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            Dialog::None => return,
            _ => String::new(),
        };
        let mut result = None;
        let dirty = match &d {
            Dialog::NewNote { name, .. } | Dialog::NewFolder { name, .. } => !name.trim().is_empty(),
            Dialog::Rename { path, name } => {
                let orig = if path.is_file() {
                    note_name(path)
                } else {
                    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
                };
                name.trim() != orig
            }
            _ => false,
        };
        {
            let (title, confirm, name) = match &mut d {
                Dialog::NewNote { name, .. } => ("New note", "Create", Some(name)),
                Dialog::NewFolder { name, .. } => ("New folder", "Create", Some(name)),
                Dialog::Rename { name, .. } => ("Rename", "Rename", Some(name)),
                Dialog::Delete { .. } => ("Move to trash", "Move to trash", None),
                Dialog::None => unreachable!(),
            };
            let confirming = self.confirm.is_some();
            let resp = Modal::new(Id::unique("dialog")).frame(dialog_frame()).show(ctx, |ui| {
                ui.set_width(360.0);
                ui.label(RichText::new(title).size(16.0).color(th().bright));
                ui.add_space(10.0);
                match name {
                    Some(name) => {
                        let r = ui.add(
                            TextEdit::singleline(name)
                                .desired_width(f32::INFINITY)
                                .margin(vec2(10.0, 8.0))
                                .hint_text("Name"),
                        );
                        if r.lost_focus() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) && !confirming {
                            result = Some(true);
                        } else if !confirming {
                            r.request_focus();
                        }
                    }
                    None => {
                        ui.label(
                            RichText::new(format!("“{trash_name}” will be moved to the vault's .trash folder."))
                                .color(th().body),
                        );
                    }
                }
                ui.add_space(14.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(primary_button(confirm)).clicked() {
                        result = Some(true);
                    }
                    if ui.add(Button::new(RichText::new("Cancel").color(th().secondary)).frame(false)).clicked() {
                        result = Some(false);
                    }
                });
            });
            // Click outside / Escape closes; typed text asks before it's thrown away.
            if result.is_none() && self.confirm.is_none() && resp.should_close() {
                if dirty {
                    self.confirm = Some(shell::Confirm::Dialog);
                } else {
                    result = Some(false);
                }
            }
        }
        match (result, d) {
            (Some(true), Dialog::NewNote { dir, name }) => self.create_note(&dir, &name),
            (Some(true), Dialog::NewFolder { dir, name }) => self.create_folder(&dir, &name),
            (Some(true), Dialog::Rename { path, name }) => self.rename(&path, &name),
            (Some(true), Dialog::Delete { path }) => self.trash(&path),
            (Some(_), _) => {}
            (None, d) => self.dialog = d,
        }
    }

    fn switcher(&mut self, ctx: &Context) {
        let Some(mut sw) = self.switcher.take() else { return };
        let (Some(v), root) = (&self.vault, self.root()) else { return };
        let q = sw.query.to_lowercase();
        let mut hits: Vec<(i32, PathBuf)> = v
            .notes_sorted()
            .into_iter()
            .filter_map(|p| {
                let rel = p.strip_prefix(&root).unwrap_or(&p).with_extension("");
                fuzzy(&q, &rel.to_string_lossy().to_lowercase()).map(|s| (s, p))
            })
            .collect();
        hits.sort_by_key(|h| -h.0);
        hits.truncate(12);

        let (down, up, enter) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::Enter),
            )
        });
        if down {
            sw.sel = (sw.sel + 1).min(hits.len().saturating_sub(1));
        }
        if up {
            sw.sel = sw.sel.saturating_sub(1);
        }
        sw.sel = sw.sel.min(hits.len().saturating_sub(1));

        let mut pick = None;
        let resp = Modal::new(Id::unique("switcher")).frame(dialog_frame()).show(ctx, |ui| {
            ui.set_width(520.0);
            let r = ui.add(
                TextEdit::singleline(&mut sw.query)
                    .desired_width(f32::INFINITY)
                    .margin(vec2(10.0, 8.0))
                    .hint_text("Find or create a note…"),
            );
            r.request_focus();
            if r.changed() {
                sw.sel = 0;
            }
            ui.add_space(6.0);
            for (i, (_, p)) in hits.iter().enumerate() {
                let rel = p.strip_prefix(&root).unwrap_or(p).with_extension("");
                let name = note_name(p);
                let folder = rel.parent().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
                if resp.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                    sw.sel = i;
                }
                if i == sw.sel {
                    ui.painter().rect_filled(rect, CornerRadius::same(6), selected());
                }
                let painter = ui.painter();
                let y = rect.center().y;
                painter.text(
                    egui::pos2(rect.left() + 10.0, y),
                    egui::Align2::LEFT_CENTER,
                    &name,
                    egui::FontId::proportional(14.0),
                    if i == sw.sel { th().bright } else { th().text },
                );
                painter.text(
                    egui::pos2(rect.right() - 10.0, y),
                    egui::Align2::RIGHT_CENTER,
                    folder,
                    egui::FontId::proportional(12.0),
                    th().muted,
                );
                if resp.clicked() {
                    pick = Some(Some(p.clone()));
                }
            }
            if hits.is_empty() && !sw.query.trim().is_empty() {
                ui.label(RichText::new(format!("Enter to create “{}”", sw.query.trim())).color(th().body));
            }
        });
        if enter {
            pick = Some(hits.get(sw.sel).map(|h| h.1.clone()));
        }
        // Nothing to lose in a search box: outside click / Escape just closes.
        let esc = pick.is_none() && resp.should_close();
        match pick {
            Some(Some(p)) => self.open_note(p),
            Some(None) if !sw.query.trim().is_empty() => {
                let name = sw.query.trim().to_string();
                self.create_note(&self.root(), &name);
            }
            _ if esc => {}
            Some(None) => {}
            None => self.switcher = Some(sw),
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.dropped_files(&ctx);
        if self.vault.is_none() {
            self.welcome(ui);
            return;
        }
        self.poll_background();
        if self.dialog_open() {
            // Let the dialog own the keyboard.
        } else {
            self.shortcuts(ui);
        }

        // Autosave shortly after typing stops, and always on close.
        let now = ui.input(|i| i.time);
        if self.dirty {
            if now - self.last_edit > AUTOSAVE_SECS {
                self.save();
            } else {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }
        if ui.input(|i| i.viewport().close_requested()) {
            self.save();
        }
        if let Some((_, t)) = &self.notice {
            if now - t > 5.0 {
                self.notice = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }

        // Menu bar and status bar first so they span the full width.
        Panel::top("menu-bar")
            .frame(Frame::new().fill(th().bg).inner_margin(Margin { left: 8, right: 8, top: 3, bottom: 2 }))
            .show(ui, |ui| self.menu_bar(ui));
        if self.settings.status_bar {
            Panel::bottom("status")
                .frame(Frame::new().fill(th().bg).inner_margin(Margin::symmetric(12, 4)))
                .show(ui, |ui| self.status_bar(ui));
        }
        Panel::left("rail")
            .resizable(false)
            .exact_size(52.0)
            .frame(Frame::new().fill(th().bg))
            .show(ui, |ui| self.rail(ui));
        if self.settings.left_open {
            Panel::left("left")
                .resizable(true)
                .default_size(260.0)
                .min_size(180.0)
                .frame(Frame::new().fill(th().panel).inner_margin(Margin::symmetric(10, 12)))
                .show(ui, |ui| self.left_panel(ui));
        }
        if self.settings.right_open {
            Panel::right("right")
                .resizable(true)
                .default_size(280.0)
                .min_size(220.0)
                .frame(Frame::new().fill(th().panel).inner_margin(Margin::symmetric(12, 12)))
                .show(ui, |ui| self.right_panel(ui));
        }
        CentralPanel::default().frame(Frame::new().fill(th().bg)).show(ui, |ui| {
            Panel::top("center-header")
                .frame(Frame::new().fill(th().bg).inner_margin(Margin::symmetric(16, 7)))
                .show(ui, |ui| self.center_header(ui));
            self.main_view(ui);
        });

        self.dialogs(&ctx);
        self.switcher(&ctx);
        self.settings_window(&ctx);
        self.confirm_window(&ctx);
        self.plugin_requests();
        self.save_layout();
    }
}

impl App {
    /// View menu choices are remembered: write them out when they change.
    fn save_layout(&mut self) {
        let s = &self.settings;
        let now = (s.left_open, s.right_open, s.status_bar, s.theme.clone());
        if now != self.saved_layout && !self.settings_open {
            self.saved_layout = now;
            self.settings.save();
        }
    }

    /// A `.theme` file dropped on the window is installed and switched to.
    fn dropped_files(&mut self, ctx: &Context) {
        let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for f in files {
            if f.extension().is_some_and(|x| x == "theme") {
                let text = fs::read_to_string(&f).unwrap_or_default();
                match theme::import(&text, &note_name(&f)) {
                    Ok(name) => {
                        self.themes = theme::load_all();
                        self.set_theme(&name);
                        self.notice = Some((format!("Installed theme “{name}”"), ctx.input(|i| i.time)));
                    }
                    Err(e) => self.error = Some(format!("Couldn't install theme: {e}")),
                }
            }
        }
    }

    /// Switch to the theme called `name` (live; saved with the layout).
    pub(crate) fn set_theme(&mut self, name: &str) {
        if let Some(t) = self.themes.iter().find(|t| t.name == name) {
            theme::apply(&self.ctx, &t.palette);
            self.settings.theme = t.name.clone();
        }
    }
}

impl App {
    fn dialog_open(&self) -> bool {
        !matches!(self.dialog, Dialog::None) || self.switcher.is_some() || self.settings_open || self.confirm.is_some()
    }
}

fn conflict_red() -> Color32 {
    th().red
}

fn dialog_frame() -> Frame {
    Frame::new()
        .fill(th().panel)
        .stroke(egui::Stroke::new(1.0, th().border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(18))
}

fn primary_button(label: &str) -> Button<'_> {
    Button::new(RichText::new(label).color(th().bg).size(14.0))
        .fill(th().bright)
        .corner_radius(CornerRadius::same(255))
        .min_size(vec2(0.0, 34.0))
}

fn expand_home(s: &str) -> PathBuf {
    match (s.strip_prefix("~"), std::env::var("HOME")) {
        (Some(rest), Ok(h)) => PathBuf::from(format!("{h}{rest}")),
        _ => PathBuf::from(s),
    }
}

/// Substring match ranks above subsequence match; earlier and shorter is better.
fn fuzzy(q: &str, s: &str) -> Option<i32> {
    if q.is_empty() {
        return Some(0);
    }
    if let Some(i) = s.find(q) {
        return Some(1000 - i as i32 - s.len() as i32);
    }
    let mut it = s.chars();
    q.chars().all(|c| it.any(|x| x == c)).then(|| 100 - s.len() as i32)
}
