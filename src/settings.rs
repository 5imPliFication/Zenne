//! User settings, stored as `key=value` lines in the config dir.

use std::fs;
use std::path::PathBuf;

/// A font face on disk.
#[derive(Clone, PartialEq, Debug)]
pub struct FontRef {
    pub name: String,
    pub path: PathBuf,
    pub index: u32,
}

impl FontRef {
    fn encode(&self) -> String {
        format!("{}|{}|{}", self.name, self.index, self.path.display())
    }
    fn decode(s: &str) -> Option<Self> {
        let mut it = s.splitn(3, '|');
        let (name, index, path) = (it.next()?, it.next()?.parse().ok()?, PathBuf::from(it.next()?));
        path.is_file().then(|| FontRef { name: name.to_string(), path, index })
    }
}

/// How Zenne uses git (Settings → Git).
#[derive(Clone, PartialEq, Debug)]
pub struct GitSettings {
    /// Off: no source control panel and no git commands at all.
    pub enabled: bool,
    /// Minutes between automatic commit + pull + push. 0 = off.
    pub autosync_min: u32,
    /// Pull as soon as a vault opens.
    pub pull_on_open: bool,
    /// Push right after each commit.
    pub push_after_commit: bool,
    /// Pull with rebase (true) or merge.
    pub rebase: bool,
    /// Commit message when none is typed: `{count}`, `{date}` and `{time}` are filled in.
    pub message: String,
}

pub const DEFAULT_COMMIT_MESSAGE: &str = "Update {count}";

impl Default for GitSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            autosync_min: 0,
            pull_on_open: false,
            push_after_commit: false,
            rebase: true,
            message: DEFAULT_COMMIT_MESSAGE.into(),
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Settings {
    pub ui_font: Option<FontRef>,
    pub editor_font: Option<FontRef>,
    pub editor_bold: Option<FontRef>,
    pub code_font: Option<FontRef>,
    pub ui_scale: f32,
    pub editor_size: f32,
    pub column: f32,
    pub git: GitSettings,
    /// Name of the theme in use.
    pub theme: String,
    // Layout, changed from the View menu and remembered between runs.
    pub left_open: bool,
    pub right_open: bool,
    pub status_bar: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ui_font: None,
            editor_font: None,
            editor_bold: None,
            code_font: None,
            ui_scale: 1.0,
            editor_size: 15.0,
            column: 760.0,
            git: GitSettings::default(),
            theme: crate::theme::DEFAULT.into(),
            left_open: true,
            right_open: true,
            status_bar: true,
        }
    }
}

pub fn config_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    let dir = base.join("zenne");
    // The app used to be called File Vault: carry its settings over once.
    let old = base.join("file-vault");
    if !dir.exists() && old.is_dir() && fs::create_dir_all(&dir).is_ok() {
        for e in fs::read_dir(&old).into_iter().flatten().flatten() {
            let _ = fs::copy(e.path(), dir.join(e.file_name()));
        }
    }
    Some(dir)
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Settings::default();
        let Some(text) = config_dir().and_then(|d| fs::read_to_string(d.join("settings")).ok()) else {
            return s;
        };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let num = |d: f32| v.trim().parse::<f32>().unwrap_or(d);
            match k.trim() {
                "ui_font" => s.ui_font = FontRef::decode(v),
                "editor_font" => s.editor_font = FontRef::decode(v),
                "editor_bold" => s.editor_bold = FontRef::decode(v),
                "code_font" => s.code_font = FontRef::decode(v),
                "ui_scale" => s.ui_scale = num(1.0).clamp(0.7, 2.0),
                "editor_size" => s.editor_size = num(15.0).clamp(10.0, 32.0),
                "column" => s.column = num(760.0).clamp(400.0, 2000.0),
                "autosync_min" => s.git.autosync_min = v.trim().parse().unwrap_or(0),
                "git_enabled" => s.git.enabled = v.trim() != "false",
                "git_pull_on_open" => s.git.pull_on_open = v.trim() == "true",
                "git_push_after_commit" => s.git.push_after_commit = v.trim() == "true",
                "git_rebase" => s.git.rebase = v.trim() != "false",
                "git_message" if !v.trim().is_empty() => s.git.message = v.trim().to_string(),
                "theme" if !v.trim().is_empty() => s.theme = v.trim().to_string(),
                "left_open" => s.left_open = v.trim() != "false",
                "right_open" => s.right_open = v.trim() != "false",
                "status_bar" => s.status_bar = v.trim() != "false",
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let Some(dir) = config_dir() else { return };
        let f = |o: &Option<FontRef>| o.as_ref().map(FontRef::encode).unwrap_or_default();
        let text = format!(
            "ui_font={}\neditor_font={}\neditor_bold={}\ncode_font={}\nui_scale={}\neditor_size={}\ncolumn={}\nautosync_min={}\ngit_enabled={}\ngit_pull_on_open={}\ngit_push_after_commit={}\ngit_rebase={}\ngit_message={}\ntheme={}\nleft_open={}\nright_open={}\nstatus_bar={}\n",
            f(&self.ui_font),
            f(&self.editor_font),
            f(&self.editor_bold),
            f(&self.code_font),
            self.ui_scale,
            self.editor_size,
            self.column,
            self.git.autosync_min,
            self.git.enabled,
            self.git.pull_on_open,
            self.git.push_after_commit,
            self.git.rebase,
            self.git.message.replace('\n', " "),
            self.theme,
            self.left_open,
            self.right_open,
            self.status_bar
        );
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join("settings"), text);
    }

    pub fn fonts_differ(&self, o: &Settings) -> bool {
        self.ui_font != o.ui_font
            || self.editor_font != o.editor_font
            || self.editor_bold != o.editor_bold
            || self.code_font != o.code_font
    }
}
