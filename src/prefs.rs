//! The settings window: General, Theme, Keys and Plugins pages.
//!
//! Settings, theme colours and key bindings are a live draft until *Done*; closing with
//! unsaved changes asks first (see `CLAUDE.md`). Actions that make or remove files
//! (duplicate, import or delete a theme; turn a plugin on) take effect at once.

use crate::fonts::{self, Family};
use crate::settings::FontRef;
use crate::shell::{Confirm, SettingsTab, open_external};
use crate::theme::{self, FIELDS, Theme, th};
use crate::{App, dialog_frame, keys, plugins, primary_button};
use egui::{
    Align, Button, ComboBox, Context, CornerRadius, Event, FontId, Frame, Id, Key, Layout, Modal, PopupCloseBehavior,
    RichText, ScrollArea, Slider, TextEdit, Ui, vec2,
};

const LABEL_W: f32 = 110.0;

impl App {
    pub(crate) fn open_settings(&mut self) {
        if !self.settings_open {
            self.settings_before = Some(self.settings.clone());
            self.themes_before = Some(self.themes.clone());
            self.keys_before = Some(self.keys.clone());
            self.settings_ui.recording = None;
            self.settings_ui.import = None;
            self.settings_ui.repo = None;
            if let Some(g) = &mut self.git {
                g.config = None;
                if g.status.repo {
                    g.load_config();
                }
            }
        }
        self.settings_open = true;
        if self.fonts_catalog.is_none() && self.fonts_rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let ctx = self.ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(fonts::scan());
                ctx.request_repaint();
            });
            self.fonts_rx = Some(rx);
        }
    }

    fn settings_dirty(&self) -> bool {
        self.settings_before.as_ref().is_some_and(|b| *b != self.settings)
            || self.themes_before.as_ref().is_some_and(|b| *b != self.themes)
            || self.keys_before.as_ref().is_some_and(|b| *b != self.keys)
            || self.settings_ui.repo.as_ref().is_some_and(|(a, b)| a != b)
    }

    pub(crate) fn settings_window(&mut self, ctx: &Context) {
        if !self.settings_open {
            return;
        }
        let before = self.settings.clone();
        let mut close = false;
        let resp = Modal::new(Id::unique("settings")).frame(dialog_frame()).show(ctx, |ui| {
            ui.set_width(600.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Settings").size(18.0).color(th().bright));
                ui.add_space(18.0);
                for (tab, label) in [
                    (SettingsTab::General, "General"),
                    (SettingsTab::Theme, "Theme"),
                    (SettingsTab::Keys, "Keys"),
                    (SettingsTab::Git, "Git"),
                    (SettingsTab::Plugins, "Plugins"),
                ] {
                    let on = self.settings_ui.tab == tab;
                    let b = Button::new(RichText::new(label).size(13.0).color(if on { th().bright } else { th().body }))
                        .fill(if on { th().selected } else { egui::Color32::TRANSPARENT })
                        .corner_radius(CornerRadius::same(6))
                        .min_size(vec2(0.0, 26.0));
                    if ui.add(b).clicked() {
                        self.settings_ui.tab = tab;
                        self.settings_ui.recording = None;
                    }
                }
            });
            ui.add_space(12.0);
            // Same height on every page, so the window doesn't jump around.
            let h = (ctx.content_rect().height() - 220.0).clamp(240.0, 560.0);
            ScrollArea::vertical().id_salt("settings-page").max_height(h).min_scrolled_height(h).auto_shrink([false, true]).show(ui, |ui| {
                ui.set_min_height(h);
                match self.settings_ui.tab {
                    SettingsTab::General => self.general_page(ui),
                    SettingsTab::Theme => self.theme_page(ui),
                    SettingsTab::Keys => self.keys_page(ui),
                    SettingsTab::Git => self.git_page(ui),
                    SettingsTab::Plugins => self.plugins_page(ui),
                }
            });
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(primary_button("Done")).clicked() {
                    close = true;
                }
                let reset = match self.settings_ui.tab {
                    SettingsTab::General => Some("Reset to defaults"),
                    SettingsTab::Keys => Some("Reset all keys"),
                    SettingsTab::Git => Some("Reset to defaults"),
                    _ => None,
                };
                if let Some(r) = reset
                    && ui.add(Button::new(RichText::new(r).color(th().body)).frame(false)).clicked()
                {
                    if self.settings_ui.tab == SettingsTab::Keys {
                        self.keys.overrides.clear();
                    } else if self.settings_ui.tab == SettingsTab::Git {
                        self.settings.git = Default::default();
                    } else {
                        // Keep the layout, theme and git settings: those aren't on this page.
                        let s = &self.settings;
                        let (l, r, st, t, g) = (s.left_open, s.right_open, s.status_bar, s.theme.clone(), s.git.clone());
                        self.settings =
                            crate::settings::Settings { left_open: l, right_open: r, status_bar: st, theme: t, git: g, ..Default::default() };
                    }
                }
            });
        });
        if self.settings.fonts_differ(&before) {
            fonts::install(ctx, &self.settings);
        } else if self.settings.ui_scale != before.ui_scale && !ctx.input(|i| i.pointer.any_down()) {
            ctx.set_zoom_factor(self.settings.ui_scale);
        }
        if close {
            self.close_settings(true);
        } else if self.confirm.is_none() && self.settings_ui.recording.is_none() && resp.should_close() {
            // Click outside / Escape: edits are a live preview until Done, so ask first.
            if self.settings_dirty() {
                self.confirm = Some(Confirm::Settings);
            } else {
                self.close_settings(false);
            }
        }
    }

    /// Close the settings window, keeping (`save`) or reverting the edits made in it.
    pub(crate) fn close_settings(&mut self, save: bool) {
        let before = self.settings_before.take();
        let themes_before = self.themes_before.take();
        let keys_before = self.keys_before.take();
        let repo = self.settings_ui.repo.take();
        if save {
            self.settings.save();
            if let Some(g) = &mut self.git
                && let Some((old, new)) = &repo
            {
                g.save_config(old, new);
            }
            // Git turned on or off.
            let want = self.settings.git.enabled;
            if want != self.git.is_some() {
                self.git = match (&self.vault, want) {
                    (Some(v), true) => Some(crate::git::Git::new(v.root.clone(), self.ctx.clone(), self.settings.git.clone())),
                    _ => None,
                };
                self.diff_stale = true;
            }
            self.saved_layout =
                (self.settings.left_open, self.settings.right_open, self.settings.status_bar, self.settings.theme.clone());
            if keys_before.as_ref() != Some(&self.keys) {
                self.keys.save();
            }
            for t in &self.themes {
                let old = themes_before.as_ref().and_then(|b| b.iter().find(|o| o.file == t.file));
                if t.file.is_some()
                    && old != Some(t)
                    && let Err(e) = t.save()
                {
                    self.error = Some(format!("Couldn't save theme {}: {e}", t.name));
                }
            }
        } else {
            if let Some(b) = before
                && b != self.settings
            {
                let fonts = b.fonts_differ(&self.settings);
                self.settings = b;
                if fonts {
                    fonts::install(&self.ctx, &self.settings);
                }
            }
            if let Some(k) = keys_before {
                self.keys = k;
            }
            if let Some(t) = themes_before {
                self.themes = t;
            }
            let name = self.settings.theme.clone();
            self.set_theme(&name);
        }
        self.ctx.set_zoom_factor(self.settings.ui_scale);
        self.settings_open = false;
        self.settings_ui.recording = None;
        self.font_filter.clear();
    }

    // ---------------------------------------------------------------- general

    fn general_page(&mut self, ui: &mut Ui) {
        let catalog = self.fonts_catalog.as_ref();
        let s = &mut self.settings;
        let filter = &mut self.font_filter;
        section(ui, "Interface");
        egui::Grid::new("ui-grid").num_columns(2).min_col_width(LABEL_W).spacing(vec2(18.0, 10.0)).show(ui, |ui| {
            ui.label(RichText::new("Font").color(th().body));
            if let Some(pick) = font_picker(ui, "ui-font", &s.ui_font, catalog, filter, false) {
                s.ui_font = pick.map(|f| f.regular.clone());
            }
            ui.end_row();
            ui.label(RichText::new("Zoom").color(th().body));
            ui.add(Slider::new(&mut s.ui_scale, 0.7..=2.0).step_by(0.05).fixed_decimals(2));
            ui.end_row();
        });

        ui.add_space(14.0);
        section(ui, "Editor");
        egui::Grid::new("ed-grid").num_columns(2).min_col_width(LABEL_W).spacing(vec2(18.0, 10.0)).show(ui, |ui| {
            ui.label(RichText::new("Font").color(th().body));
            if let Some(pick) = font_picker(ui, "ed-font", &s.editor_font, catalog, filter, false) {
                s.editor_font = pick.map(|f| f.regular.clone());
                s.editor_bold = pick.and_then(|f| f.bold.clone());
            }
            ui.end_row();
            ui.label(RichText::new("Size").color(th().body));
            ui.add(Slider::new(&mut s.editor_size, 11.0..=26.0).step_by(0.5).suffix(" px"));
            ui.end_row();
            ui.label(RichText::new("Code font").color(th().body));
            if let Some(pick) = font_picker(ui, "code-font", &s.code_font, catalog, filter, true) {
                s.code_font = pick.map(|f| f.regular.clone());
            }
            ui.end_row();
            ui.label(RichText::new("Line width").color(th().body));
            ui.add(Slider::new(&mut s.column, 480.0..=1400.0).step_by(20.0).suffix(" px"));
            ui.end_row();
        });
        ui.add_space(10.0);
        Frame::new().fill(th().bg).corner_radius(8).inner_margin(12).stroke(egui::Stroke::new(1.0, th().line)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let size = s.editor_size;
            ui.label(RichText::new("A heading in your editor font").font(FontId::new(size * 1.45, fonts::editor_bold())).color(th().bright));
            ui.label(RichText::new("The quick brown fox jumps over the lazy dog. 0123456789").font(FontId::new(size, fonts::editor())).color(th().text));
            ui.label(RichText::new("let code = \"monospace\"; // 0O1lI").font(FontId::monospace(size * 0.9)).color(th().accent_text));
        });
    }

    // ---------------------------------------------------------------- git

    fn git_page(&mut self, ui: &mut Ui) {
        let hint = |ui: &mut Ui, t: &str| {
            ui.label(RichText::new(t).size(12.0).color(th().muted));
        };
        let g = &mut self.settings.git;
        section(ui, "Git");
        ui.checkbox(&mut g.enabled, "Use git");
        hint(ui, "Off hides source control and runs no git commands. Takes effect when you press Done.");
        let on = g.enabled;

        ui.add_space(14.0);
        ui.add_enabled_ui(on, |ui| {
            section(ui, "Syncing");
            egui::Grid::new("git-sync").num_columns(2).min_col_width(LABEL_W).spacing(vec2(18.0, 10.0)).show(ui, |ui| {
                ui.label(RichText::new("Auto-sync every").color(th().body));
                ui.add(Slider::new(&mut g.autosync_min, 0..=120).suffix(" min"));
                ui.end_row();
                ui.label(RichText::new("When pulling").color(th().body));
                ui.horizontal(|ui| {
                    ui.radio_value(&mut g.rebase, true, "Rebase");
                    ui.radio_value(&mut g.rebase, false, "Merge");
                });
                ui.end_row();
            });
            hint(ui, "Auto-sync commits all changes, pulls and pushes on a timer; 0 turns it off. Rebase keeps history in a straight line; merge records a merge commit.");
            ui.add_space(6.0);
            ui.checkbox(&mut g.pull_on_open, "Pull when a vault opens");
            ui.checkbox(&mut g.push_after_commit, "Push after every commit");

            ui.add_space(14.0);
            section(ui, "Commits");
            egui::Grid::new("git-commit").num_columns(2).min_col_width(LABEL_W).spacing(vec2(18.0, 10.0)).show(ui, |ui| {
                ui.label(RichText::new("Message").color(th().body));
                ui.add(TextEdit::singleline(&mut g.message).desired_width(300.0).hint_text(crate::settings::DEFAULT_COMMIT_MESSAGE));
                ui.end_row();
            });
            let example = crate::git::default_message(&g.message, 3, crate::compose::now());
            hint(ui, &format!("Used when you commit without typing a message. {{count}}, {{date}} and {{time}} are filled in, e.g. \"{example}\"."));

            ui.add_space(14.0);
            section(ui, "This vault's repository");
            let repo = self.git.as_ref().filter(|g| g.status.repo);
            let Some(repo) = repo else {
                hint(ui, "This vault isn't a git repository yet. Initialize it from the Git panel.");
                return;
            };
            if self.settings_ui.repo.is_none()
                && let Some(c) = &repo.config
            {
                self.settings_ui.repo = Some((c.clone(), c.clone()));
            }
            let Some((_, r)) = &mut self.settings_ui.repo else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    hint(ui, "Reading…");
                });
                return;
            };
            egui::Grid::new("git-repo").num_columns(2).min_col_width(LABEL_W).spacing(vec2(18.0, 10.0)).show(ui, |ui| {
                ui.label(RichText::new("Branch").color(th().body));
                ui.label(RichText::new(&repo.status.branch).color(th().text));
                ui.end_row();
                ui.label(RichText::new("Name").color(th().body));
                ui.add(TextEdit::singleline(&mut r.name).desired_width(300.0).hint_text("Your Name"));
                ui.end_row();
                ui.label(RichText::new("Email").color(th().body));
                ui.add(TextEdit::singleline(&mut r.email).desired_width(300.0).hint_text("you@example.com"));
                ui.end_row();
                ui.label(RichText::new("Remote (origin)").color(th().body));
                ui.add(TextEdit::singleline(&mut r.remote).desired_width(300.0).hint_text("git@github.com:you/notes.git"));
                ui.end_row();
            });
            hint(ui, "Name and email sign this vault's commits and are saved in its own git config. Saved when you press Done.");
        });
    }

    // ---------------------------------------------------------------- theme

    fn theme_page(&mut self, ui: &mut Ui) {
        let cur = self.themes.iter().position(|t| t.name == self.settings.theme).unwrap_or(0);
        let mut pick = None;
        let mut action = None;
        ui.horizontal(|ui| {
            ComboBox::from_id_salt("theme-pick").width(200.0).selected_text(&self.themes[cur].name).show_ui(ui, |ui| {
                for (i, t) in self.themes.iter().enumerate() {
                    let label = if t.file.is_none() { format!("{}  · built-in", t.name) } else { t.name.clone() };
                    if ui.selectable_label(i == cur, label).clicked() {
                        pick = Some(t.name.clone());
                    }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let small = |s: &str| Button::new(RichText::new(s).size(12.5).color(th().body)).frame(false);
                if self.themes[cur].file.is_some() && ui.add(small("Delete")).clicked() {
                    action = Some("delete");
                }
                if ui.add(small("Folder")).on_hover_text("Open the themes folder").clicked() {
                    action = Some("folder");
                }
                if ui.add(small("Import")).on_hover_text("Paste a theme someone shared").clicked() {
                    action = Some("import");
                }
                if ui.add(small("Copy")).on_hover_text("Copy this theme as text, to share it").clicked() {
                    action = Some("copy");
                }
                if ui.add(small("Duplicate")).on_hover_text("Make an editable copy").clicked() {
                    action = Some("duplicate");
                }
            });
        });
        ui.label(
            RichText::new("Themes are .theme files: share one by sending the file or its text. Drop a .theme file on the window to install it.")
                .size(12.0)
                .color(th().muted),
        );

        if let Some(text) = &mut self.settings_ui.import {
            ui.add_space(8.0);
            ui.add(TextEdit::multiline(text).code_editor().desired_rows(6).desired_width(f32::INFINITY).hint_text("Paste theme text here"));
            ui.horizontal(|ui| {
                if ui.add(Button::new("Add theme")).clicked() {
                    action = Some("import-add");
                }
                if ui.add(Button::new(RichText::new("Cancel").color(th().body)).frame(false)).clicked() {
                    action = Some("import-cancel");
                }
            });
        }

        ui.add_space(12.0);
        let t = &mut self.themes[cur];
        let editable = t.file.is_some();
        let mut changed = false;
        if editable {
            egui::Grid::new("theme-meta").num_columns(2).min_col_width(LABEL_W).spacing(vec2(18.0, 8.0)).show(ui, |ui| {
                ui.label(RichText::new("Name").color(th().body));
                let mut name = t.name.clone();
                if ui.add(TextEdit::singleline(&mut name).desired_width(200.0)).changed() && !name.trim().is_empty() {
                    t.name = name;
                    self.settings.theme = t.name.clone();
                }
                ui.end_row();
                ui.label(RichText::new("Base").color(th().body));
                ui.horizontal(|ui| {
                    changed |= ui.radio_value(&mut t.palette.dark, true, "Dark").changed();
                    changed |= ui.radio_value(&mut t.palette.dark, false, "Light").changed();
                });
                ui.end_row();
            });
            ui.add_space(6.0);
        } else {
            ui.label(RichText::new("Built-in themes can't be changed. Duplicate this one to make your own.").color(th().body));
            ui.add_space(6.0);
        }
        section(ui, "Colours");
        egui::Grid::new("theme-colours").num_columns(4).min_col_width(60.0).spacing(vec2(14.0, 8.0)).show(ui, |ui| {
            for (n, (key, what)) in FIELDS.iter().enumerate() {
                let c = t.palette.get_mut(key).unwrap();
                if editable {
                    changed |= egui::color_picker::color_edit_button_srgba(ui, c, egui::color_picker::Alpha::OnlyBlend).changed();
                } else {
                    egui::color_picker::show_color(ui, *c, ui.spacing().interact_size);
                }
                ui.label(RichText::new(*what).color(th().body)).on_hover_text(*key);
                if n % 2 == 1 {
                    ui.end_row();
                }
            }
        });
        if changed {
            theme::apply(&self.ctx, &t.palette);
        }

        if let Some(name) = pick {
            self.set_theme(&name);
        }
        match action {
            Some("duplicate") => {
                let src = self.themes[cur].clone();
                let name = (2..).map(|n| if n == 2 { format!("{} copy", src.name) } else { format!("{} copy {n}", src.name) })
                    .find(|n| !self.themes.iter().any(|t| &t.name == n))
                    .unwrap();
                let t = Theme { name: name.clone(), file: theme::new_file(&name), palette: src.palette };
                match t.save() {
                    Ok(()) => {
                        // Made on disk now, so it isn't part of the draft.
                        if let Some(b) = &mut self.themes_before {
                            b.push(t.clone());
                        }
                        self.themes.push(t);
                        self.set_theme(&name);
                    }
                    Err(e) => self.error = Some(format!("Couldn't create theme: {e}")),
                }
            }
            Some("delete") => {
                let t = self.themes.remove(cur);
                if let Some(f) = &t.file {
                    let _ = std::fs::remove_file(f);
                }
                if let Some(b) = &mut self.themes_before {
                    b.retain(|o| o.file != t.file);
                }
                self.set_theme(theme::DEFAULT);
            }
            Some("copy") => {
                ui.ctx().copy_text(self.themes[cur].to_text());
                self.notice = Some(("Theme copied. Paste it anywhere to share it.".into(), ui.input(|i| i.time)));
            }
            Some("folder") => {
                if let Some(d) = theme::dir() {
                    let _ = std::fs::create_dir_all(&d);
                    open_external(&d);
                }
            }
            Some("import") => self.settings_ui.import = Some(String::new()),
            Some("import-cancel") => self.settings_ui.import = None,
            Some("import-add") => {
                let text = self.settings_ui.import.take().unwrap_or_default();
                match theme::import(&text, "Imported") {
                    Ok(name) => {
                        let t = theme::load_all().into_iter().find(|t| t.name == name);
                        if let Some(t) = t {
                            if let Some(b) = &mut self.themes_before {
                                b.push(t.clone());
                            }
                            self.themes.push(t);
                        }
                        self.set_theme(&name);
                    }
                    Err(e) => self.error = Some(format!("Couldn't import theme: {e}")),
                }
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------------- keys

    fn keys_page(&mut self, ui: &mut Ui) {
        // Record a key for the command waiting for one.
        if let Some(id) = self.settings_ui.recording.clone() {
            let got = ui.input_mut(|i| {
                let mut got = None;
                i.events.retain(|e| match e {
                    Event::Key { key, pressed: true, modifiers, .. } if got.is_none() && !keys::is_modifier(*key) => {
                        got = Some((*key, *modifiers));
                        false
                    }
                    Event::Key { .. } | Event::Text(_) => false,
                    _ => true,
                });
                got
            });
            match got {
                Some((Key::Escape, m)) if m.is_none() => self.settings_ui.recording = None,
                Some((Key::Backspace | Key::Delete, m)) if m.is_none() => {
                    self.keys.set(&id, None);
                    self.settings_ui.recording = None;
                }
                Some((key, m)) => {
                    let mut mods = egui::Modifiers::NONE;
                    mods.shift = m.shift;
                    mods.alt = m.alt;
                    if m.command || m.ctrl {
                        mods.command = true;
                        mods.ctrl = !cfg!(target_os = "macos");
                        mods.mac_cmd = cfg!(target_os = "macos");
                    }
                    self.keys.set(&id, Some(egui::KeyboardShortcut::new(mods, key)));
                    self.settings_ui.recording = None;
                }
                None => {}
            }
        }

        ui.add(
            TextEdit::singleline(&mut self.settings_ui.key_filter)
                .hint_text("Filter commands")
                .desired_width(f32::INFINITY)
                .margin(vec2(10.0, 6.0)),
        );
        ui.label(
            RichText::new("Click a key to change it, then press the new keys. Esc cancels, Backspace unbinds.")
                .size(12.0)
                .color(th().muted),
        );
        ui.add_space(6.0);
        let cmds = self.command_list();
        let filter = self.settings_ui.key_filter.to_lowercase();
        // Who else uses each key, to flag clashes.
        let mut by_key: std::collections::HashMap<String, Vec<&str>> = Default::default();
        for (id, title) in &cmds {
            let l = self.keys.label(id);
            if !l.is_empty() {
                by_key.entry(l).or_default().push(title);
            }
        }
        let mut record = None;
        let mut reset = None;
        egui::Grid::new("keys-grid").num_columns(3).striped(false).spacing(vec2(12.0, 4.0)).min_col_width(10.0).show(ui, |ui| {
            for (id, title) in &cmds {
                if !filter.is_empty() && !title.to_lowercase().contains(&filter) && !id.contains(&filter) {
                    continue;
                }
                ui.vertical(|ui| {
                    ui.set_min_width(280.0);
                    ui.label(RichText::new(title).color(th().text));
                    let l = self.keys.label(id);
                    if let Some(others) = by_key.get(&l).filter(|o| o.len() > 1) {
                        let other: Vec<&str> = others.iter().copied().filter(|o| o != title).collect();
                        ui.label(RichText::new(format!("Same key as {}", other.join(", "))).size(11.5).color(th().red));
                    }
                });
                let recording = self.settings_ui.recording.as_deref() == Some(id.as_str());
                let label = if recording {
                    "Press keys…".to_string()
                } else {
                    match self.keys.label(id) {
                        l if l.is_empty() => "—".into(),
                        l => l,
                    }
                };
                let b = Button::new(RichText::new(label).monospace().size(12.5).color(if recording { th().accent_text } else { th().secondary }))
                    .fill(if recording { theme::alpha(th().accent, 40) } else { th().raised })
                    .min_size(vec2(150.0, 26.0));
                if ui.add(b).clicked() {
                    record = Some(id.clone());
                }
                if self.keys.overrides.contains_key(id) {
                    if ui.add(Button::new(RichText::new("Reset").size(12.0).color(th().body)).frame(false)).clicked() {
                        reset = Some(id.clone());
                    }
                } else {
                    ui.label("");
                }
                ui.end_row();
            }
        });
        if let Some(id) = record {
            self.settings_ui.recording = Some(id);
        }
        if let Some(id) = reset {
            self.keys.overrides.remove(&id);
        }
    }

    // ---------------------------------------------------------------- plugins

    fn plugins_page(&mut self, ui: &mut Ui) {
        ui.label(
            RichText::new("Plugins are Lua scripts that run on your computer with your permissions. Only turn on plugins you trust.")
                .color(th().body),
        );
        ui.horizontal(|ui| {
            let small = |s: &str| Button::new(RichText::new(s).size(12.5).color(th().body)).frame(false);
            if ui.add(small("Open plugins folder")).clicked()
                && let Some(d) = plugins::dir()
            {
                let _ = std::fs::create_dir_all(&d);
                open_external(&d);
            }
            if ui.add(small("Look for new plugins")).clicked() {
                self.plugins.discover();
                self.plugins_changed();
            }
        });
        ui.add_space(8.0);
        if self.plugins.list.is_empty() {
            ui.label(RichText::new("No plugins yet. Each plugin is a folder with a plugin.lua inside the plugins folder.").color(th().muted));
        }
        let mut toggle = None;
        let mut reload = None;
        for (i, p) in self.plugins.list.iter().enumerate() {
            crate::shell::hairline(ui);
            ui.horizontal(|ui| {
                let mut on = p.enabled;
                if ui.checkbox(&mut on, "").changed() {
                    toggle = Some((i, on));
                }
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&p.name).color(th().bright));
                        if !p.version.is_empty() {
                            ui.label(RichText::new(&p.version).size(12.0).color(th().muted));
                        }
                    });
                    if !p.description.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&p.description).size(12.5).color(th().body)).wrap());
                    }
                    ui.label(RichText::new(p.dir.to_string_lossy()).size(11.5).color(th().muted));
                    if let Some(e) = &p.error {
                        ui.add(egui::Label::new(RichText::new(e).size(12.0).color(th().red)).wrap());
                    }
                });
                if p.enabled {
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        if ui.add(Button::new(RichText::new("Reload").size(12.5).color(th().body)).frame(false)).clicked() {
                            reload = Some(i);
                        }
                    });
                }
            });
        }
        if let Some((i, on)) = toggle {
            if !on {
                self.close_plugin_view(i);
            }
            self.plugins.set_enabled(i, on);
            self.plugins_changed();
        }
        if let Some(i) = reload {
            self.close_plugin_view(i);
            self.plugins.reload(i);
            self.plugins_changed();
        }
    }

    /// Close the file view if plugin `i` is showing it (it's about to be reloaded or turned off).
    fn close_plugin_view(&mut self, i: usize) {
        let id = self.plugins.list[i].id.clone();
        if self.file_view.as_ref().is_some_and(|v| v.plugin == id) {
            self.close_file_view();
        }
    }
}

fn section(ui: &mut Ui, title: &str) {
    ui.label(RichText::new(title).size(12.5).color(th().muted));
    ui.add_space(4.0);
}

/// Searchable font dropdown. Returns `Some(None)` for "Default", `Some(Some(f))` for a family.
fn font_picker<'a>(
    ui: &mut Ui,
    id: &str,
    current: &Option<FontRef>,
    catalog: Option<&'a Vec<Family>>,
    filter: &mut String,
    mono_only: bool,
) -> Option<Option<&'a Family>> {
    let mut pick = None;
    let name = current.as_ref().map_or("Default", |f| f.name.as_str());
    ComboBox::from_id_salt(id)
        .width(260.0)
        .height(340.0)
        .selected_text(name)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let Some(cat) = catalog else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading system fonts…");
                });
                return;
            };
            ui.add(TextEdit::singleline(filter).hint_text("Search fonts").desired_width(f32::INFINITY)).request_focus();
            if ui.selectable_label(current.is_none(), "Default").clicked() {
                pick = Some(None);
            }
            let f = filter.to_lowercase();
            for fam in cat {
                if (mono_only && !fam.mono) || (!f.is_empty() && !fam.name.to_lowercase().contains(&f)) {
                    continue;
                }
                let sel = current.as_ref().is_some_and(|c| c.name == fam.name);
                if ui.selectable_label(sel, &fam.name).clicked() {
                    pick = Some(Some(fam));
                }
            }
            if pick.is_some() {
                filter.clear();
                ui.close();
            }
        });
    pick
}
