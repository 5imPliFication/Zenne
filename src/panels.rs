//! The git side panel and background polling.

use crate::theme::*;
use crate::{App, primary_button};
use egui::{
    Button, FontId, Key, Layout, RichText, ScrollArea, Sense, TextEdit, Ui, vec2,
};
use std::path::PathBuf;
use std::time::Duration;


enum GitAction {
    Init,
    Commit,
    Sync,
    Pull,
    Push,
    AddRemote,
    Open(PathBuf),
}

impl App {
    pub(crate) fn poll_background(&mut self) {
        if let Some(rx) = &self.fonts_rx
            && let Ok(catalog) = rx.try_recv()
        {
            self.fonts_catalog = Some(catalog);
            self.fonts_rx = None;
        }

        if self.search.poll(|| self.vault.as_ref().map(|v| v.notes_sorted()).unwrap_or_default()) {
            self.search_ui.ran = None; // fresh index: re-run the query
        }

        let touched = self.git.as_mut().is_some_and(|g| g.poll());
        // A pull that stops on conflicts brings up the conflicts screen once.
        let conflicts = self.git.as_ref().map_or(0, |g| g.status.conflicts().count());
        if conflicts > 0 && self.seen_conflicts == 0 {
            self.conflicts_open = true;
            self.settings.right_open = false; // the screen shows the same status; give it the room
        }
        self.seen_conflicts = conflicts;
        if touched {
            // A pull may have changed files under us.
            self.rescan();
            if !self.dirty
                && let Some(c) = self.current.clone()
            {
                match std::fs::read_to_string(&c) {
                    Ok(t) => self.text = t,
                    Err(_) => {
                        self.current = None;
                        self.text.clear();
                    }
                }
            }
        }

        if let Some(g) = &mut self.git
            && g.opts != self.settings.git
        {
            g.opts = self.settings.git.clone();
        }
        let minutes = self.settings.git.autosync_min;
        if minutes > 0 {
            let now = self.ctx.input(|i| i.time);
            let ready = self.git.as_ref().is_some_and(|g| g.status.repo && g.busy.is_none() && g.status.op.is_none());
            if ready && now - self.last_autosync > minutes as f64 * 60.0 {
                self.last_autosync = now;
                self.save();
                if let Some(g) = &mut self.git {
                    g.sync();
                }
            }
            self.ctx.request_repaint_after(Duration::from_secs(30));
        }
    }

    pub(crate) fn git_panel(&mut self, ui: &mut Ui) {
        let root = self.root();
        let current = self.current.clone();
        let mut action = None;
        let Some(g) = self.git.as_mut() else {
            ui.label(RichText::new("Source control").size(12.5).color(th().muted));
            ui.add_space(6.0);
            ui.label(RichText::new("Git is turned off.").color(th().body));
            ui.add_space(8.0);
            if ui.button("Git settings…").clicked() {
                self.settings_ui.tab = crate::shell::SettingsTab::Git;
                self.open_settings();
            }
            return;
        };

        // Keep the diff of the open note fresh.
        if let Some(c) = &current
            && (self.diff_stale || g.diff.as_ref().is_none_or(|(p, _)| p != c))
            && g.status.repo
        {
            g.load_diff(c);
            self.diff_stale = false;
        }

        ui.horizontal(|ui| {
            ui.label(RichText::new("Source control").size(12.5).color(th().muted));
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(b) = &g.busy {
                    ui.label(RichText::new(format!("{b}…")).size(12.0).color(th().body));
                    ui.spinner();
                }
            });
        });
        ui.add_space(6.0);

        if !g.available || !g.status.repo {
            if g.available {
                ui.label(RichText::new("This vault isn't a git repository yet.").color(th().body));
                ui.add_space(8.0);
                if ui.add_enabled(g.busy.is_none(), primary_button("Initialize repository")).clicked() {
                    action = Some(GitAction::Init);
                }
            }
            message(ui, &g.message);
            self.run_git(action);
            return;
        }

        let conflicts = g.status.conflicts().count();
        if conflicts > 0 || g.status.op.is_some() {
            let label = if conflicts > 0 { format!("Resolve {conflicts} conflicts") } else { "Finish the pull".into() };
            let b = Button::new(RichText::new(label).color(th().red)).min_size(vec2(ui.available_width(), 30.0));
            if ui.add(b).clicked() {
                self.conflicts_open = true;
            }
            ui.add_space(8.0);
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(&g.status.branch).color(th().bright));
            let mut sync_state = Vec::new();
            if g.status.ahead > 0 {
                sync_state.push(format!("{} to push", g.status.ahead));
            }
            if g.status.behind > 0 {
                sync_state.push(format!("{} to pull", g.status.behind));
            }
            if !sync_state.is_empty() {
                ui.label(RichText::new(sync_state.join(" · ")).size(12.0).color(th().accent_text));
            }
        });
        ui.add_space(8.0);

        let idle = g.busy.is_none();
        // Mid-pull (conflicts): only the conflicts screen may move things forward.
        let free = idle && g.status.op.is_none();
        let n = g.status.changes.len();
        ui.add(
            TextEdit::multiline(&mut g.commit_msg)
                .hint_text(match n {
                    0 => "Commit message".to_string(),
                    _ => crate::git::default_message(&g.opts.message, n, crate::compose::now()),
                })
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .margin(vec2(8.0, 6.0)),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(free && n > 0, primary_button("Commit")).clicked() {
                action = Some(GitAction::Commit);
            }
            let quiet = |s: &str| Button::new(RichText::new(s).color(th().secondary)).min_size(vec2(0.0, 30.0));
            if ui
                .add_enabled(free, quiet("Sync"))
                .on_hover_text("Commit everything, pull, then push")
                .clicked()
            {
                action = Some(GitAction::Sync);
            }
            let remote = g.status.remote;
            if ui.add_enabled(free && g.status.upstream, quiet("Pull")).clicked() {
                action = Some(GitAction::Pull);
            }
            if ui.add_enabled(free && remote, quiet("Push")).clicked() {
                action = Some(GitAction::Push);
            }
        });

        if !g.status.remote {
            ui.add_space(10.0);
            ui.label(RichText::new("No remote yet. Paste a repository URL to sync:").size(12.5).color(th().body));
            ui.horizontal(|ui| {
                let r = ui.add(
                    TextEdit::singleline(&mut g.remote_url)
                        .hint_text("git@github.com:you/notes.git")
                        .desired_width(ui.available_width() - 60.0),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if ui.add_enabled(idle, Button::new("Add")).clicked() || enter {
                    action = Some(GitAction::AddRemote);
                }
            });
        }
        message(ui, &g.message);

        ui.add_space(10.0);
        ui.separator();
        ui.label(RichText::new(format!("Changes  {n}")).size(12.5).color(th().muted));
        ScrollArea::vertical().id_salt("git-changes").max_height(ui.available_height() * 0.45).show(ui, |ui| {
            for (path, code) in &g.status.changes {
                let rel = path.strip_prefix(&root).unwrap_or(path);
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                if current.as_ref() == Some(path) {
                    ui.painter().rect_filled(rect, 6, selected());
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, 6, hover());
                }
                let y = rect.center().y;
                ui.painter().text(
                    egui::pos2(rect.left() + 8.0, y),
                    egui::Align2::LEFT_CENTER,
                    code,
                    FontId::monospace(12.0),
                    if *code == 'D' { th().red } else { th().accent },
                );
                let galley = ui.painter().layout(
                    rel.to_string_lossy().into_owned(),
                    FontId::proportional(13.0),
                    th().text,
                    f32::INFINITY,
                );
                ui.painter()
                    .with_clip_rect(rect.with_min_x(rect.left() + 24.0))
                    .galley(egui::pos2(rect.left() + 26.0, y - galley.size().y / 2.0), galley, th().text);
                let openable = path.extension().is_some_and(|e| e == "md") && path.is_file();
                if openable && resp.clicked() {
                    action = Some(GitAction::Open(path.clone()));
                }
            }
            if n == 0 {
                ui.label(RichText::new("Nothing to commit.").color(th().muted));
            }
        });

        if let (Some(c), Some((p, diff))) = (&current, &g.diff)
            && p == c
        {
            ui.add_space(6.0);
            ui.separator();
            ui.label(RichText::new("This note since last commit").size(12.5).color(th().muted));
            ScrollArea::both().id_salt("git-diff").auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let body: Vec<&str> = diff
                    .lines()
                    .filter(|l| !(l.starts_with("diff --git") || l.starts_with("index ") || l.starts_with("--- ") || l.starts_with("+++ ")))
                    .take(500)
                    .collect();
                if body.is_empty() {
                    ui.label(RichText::new("No changes.").color(th().muted));
                }
                for l in body {
                    let color = match l.as_bytes().first() {
                        Some(b'+') => th().accent_text,
                        Some(b'-') => th().red,
                        Some(b'@') => th().muted,
                        _ => th().body,
                    };
                    ui.add(egui::Label::new(RichText::new(l).font(FontId::monospace(12.0)).color(color)).extend());
                }
            });
        }
        self.run_git(action);
    }

    fn run_git(&mut self, action: Option<GitAction>) {
        let Some(action) = action else { return };
        if let GitAction::Open(p) = action {
            self.open_note(p);
            return;
        }
        self.save();
        let Some(g) = self.git.as_mut() else { return };
        match action {
            GitAction::Init => g.init(),
            GitAction::Commit => g.commit(),
            GitAction::Sync => g.sync(),
            GitAction::Pull => g.pull(),
            GitAction::Push => g.push(),
            GitAction::AddRemote => g.add_remote(),
            GitAction::Open(_) => unreachable!(),
        }
        self.diff_stale = true;
    }

}

fn message(ui: &mut Ui, m: &Option<(bool, String)>) {
    if let Some((ok, text)) = m {
        ui.add_space(8.0);
        ui.label(RichText::new(text).size(12.5).color(if *ok { th().body } else { th().red }));
    }
}

