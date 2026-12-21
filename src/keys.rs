//! Named commands and the keys bound to them.
//!
//! Every action Zenne offers from the keyboard has an id (`view.toggle-left`). The key map
//! binds shortcuts to ids; only changes from the defaults are written to
//! `~/.config/zenne/keys`, one `id = Ctrl+Shift+F` per line (empty = unbound).

use egui::{Key, KeyboardShortcut, Modifiers};
use std::collections::BTreeMap;
use std::fs;

/// Built-in commands: (id, title, default key).
pub const BUILTIN: &[(&str, &str, &str)] = &[
    ("note.new", "New note", "Ctrl+N"),
    ("note.quick-open", "Quick open", "Ctrl+O"),
    ("note.save", "Save note", "Ctrl+S"),
    ("note.edit-preview", "Switch edit / preview", "Ctrl+E"),
    ("vault.search", "Search all notes", "Ctrl+Shift+F"),
    ("vault.rescan", "Rescan vault", "F5"),
    ("view.files", "Show files", "Ctrl+Shift+E"),
    ("view.git", "Show git", "Ctrl+Shift+G"),
    ("view.toggle-left", "Toggle left sidebar", "Ctrl+B"),
    ("view.toggle-right", "Toggle right sidebar", "Ctrl+Shift+B"),
    ("view.toggle-status", "Toggle status bar", ""),
    ("view.graph", "Graph view", "Ctrl+G"),
    ("view.mind-map", "Mind map", "Ctrl+M"),
    ("view.zoom-in", "Zoom in", "Ctrl+Equals"),
    ("view.zoom-out", "Zoom out", "Ctrl+Minus"),
    ("view.zoom-reset", "Reset zoom", "Ctrl+0"),
    ("app.settings", "Settings", "Ctrl+Comma"),
    ("edit.bold", "Bold", ""),
    ("edit.italic", "Italic", "Ctrl+I"),
    ("edit.strike", "Strikethrough", ""),
    ("edit.code", "Inline code", ""),
    ("edit.link", "Insert link", "Ctrl+K"),
    ("edit.blocks", "Insert block (/ menu)", ""),
];

/// Shift, Ctrl, Alt and Super on their own: never a binding by themselves.
pub fn is_modifier(k: Key) -> bool {
    matches!(
        k,
        Key::ShiftLeft | Key::ShiftRight | Key::ControlLeft | Key::ControlRight | Key::AltLeft | Key::AltRight | Key::SuperLeft | Key::SuperRight
    )
}

pub fn parse(s: &str) -> Option<KeyboardShortcut> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    // "Ctrl++" ends in the Plus key.
    let (mods, key) = match s.strip_suffix("++") {
        Some(rest) => (rest, "+"),
        None => s.rsplit_once('+').unwrap_or(("", s)),
    };
    let mut m = Modifiers::NONE;
    for part in mods.split('+').filter(|p| !p.is_empty()) {
        match part.trim().to_lowercase().as_str() {
            "ctrl" | "cmd" | "command" => m.command = true,
            "shift" => m.shift = true,
            "alt" | "option" => m.alt = true,
            _ => return None,
        }
    }
    if m.command {
        m.ctrl = !cfg!(target_os = "macos");
        m.mac_cmd = cfg!(target_os = "macos");
    }
    let key = Key::from_name(key.trim()).or_else(|| Key::from_name(&key.trim().to_uppercase()))?;
    Some(KeyboardShortcut::new(m, key))
}

/// How a shortcut is stored: `Ctrl+Shift+Equals`.
pub fn encode(k: &KeyboardShortcut) -> String {
    let mut s = String::new();
    if k.modifiers.command || k.modifiers.ctrl {
        s.push_str("Ctrl+");
    }
    if k.modifiers.alt {
        s.push_str("Alt+");
    }
    if k.modifiers.shift {
        s.push_str("Shift+");
    }
    s.push_str(k.logical_key.name());
    s
}

/// How a shortcut is shown: `Ctrl+Shift+=`.
pub fn label(k: &KeyboardShortcut) -> String {
    let e = encode(k);
    let name = k.logical_key.name();
    let short = match k.logical_key {
        Key::Equals => "=",
        Key::Minus => "-",
        Key::Plus => "+",
        Key::Comma => ",",
        Key::Period => ".",
        Key::Slash => "/",
        Key::Backslash => "\\",
        Key::Semicolon => ";",
        Key::Quote => "'",
        Key::Backtick => "`",
        Key::OpenBracket => "[",
        Key::CloseBracket => "]",
        _ => name,
    };
    format!("{}{short}", &e[..e.len() - name.len()])
}

#[derive(Clone, PartialEq, Default)]
pub struct Keymap {
    /// Bindings that differ from the defaults. `None` = unbound on purpose.
    pub overrides: BTreeMap<String, Option<KeyboardShortcut>>,
    /// Default keys of plugin commands, registered at load.
    pub plugin_defaults: BTreeMap<String, Option<KeyboardShortcut>>,
}

impl Keymap {
    pub fn load() -> Self {
        let mut k = Keymap::default();
        let Some(text) = crate::settings::config_dir().and_then(|d| fs::read_to_string(d.join("keys")).ok()) else {
            return k;
        };
        for line in text.lines().filter(|l| !l.trim_start().starts_with('#')) {
            if let Some((id, key)) = line.split_once('=') {
                k.overrides.insert(id.trim().to_string(), parse(key));
            }
        }
        k
    }

    pub fn save(&self) {
        let Some(dir) = crate::settings::config_dir() else { return };
        let mut s = String::from("# Zenne key bindings that differ from the defaults. Empty = unbound.\n");
        for (id, k) in &self.overrides {
            s.push_str(&format!("{id} = {}\n", k.as_ref().map(encode).unwrap_or_default()));
        }
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join("keys"), s);
    }

    pub fn default_for(&self, id: &str) -> Option<KeyboardShortcut> {
        match BUILTIN.iter().find(|b| b.0 == id) {
            Some(b) => parse(b.2),
            None => self.plugin_defaults.get(id).copied().flatten(),
        }
    }

    pub fn get(&self, id: &str) -> Option<KeyboardShortcut> {
        match self.overrides.get(id) {
            Some(k) => *k,
            None => self.default_for(id),
        }
    }

    pub fn set(&mut self, id: &str, k: Option<KeyboardShortcut>) {
        if k == self.default_for(id) {
            self.overrides.remove(id);
        } else {
            self.overrides.insert(id.to_string(), k);
        }
    }

    pub fn label(&self, id: &str) -> String {
        self.get(id).map(|k| label(&k)).unwrap_or_default()
    }

    /// Every bound (id, key), most modifiers first so Ctrl+Shift+B wins over Ctrl+B.
    pub fn bound<'a>(&self, ids: impl Iterator<Item = &'a str>) -> Vec<(String, KeyboardShortcut)> {
        let mut v: Vec<_> = ids.filter_map(|id| self.get(id).map(|k| (id.to_string(), k))).collect();
        let weight = |k: &KeyboardShortcut| k.modifiers.shift as u8 + k.modifiers.alt as u8 + k.modifiers.command as u8;
        v.sort_by_key(|(_, k)| std::cmp::Reverse(weight(k)));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats() {
        for s in ["Ctrl+N", "Ctrl+Shift+F", "F5", "Ctrl+Equals", "Ctrl+Comma", "Alt+Shift+K", "Ctrl+0"] {
            let k = parse(s).unwrap_or_else(|| panic!("{s}"));
            assert_eq!(encode(&k), s);
        }
        assert_eq!(label(&parse("Ctrl+Equals").unwrap()), "Ctrl+=");
        assert_eq!(encode(&parse("ctrl+shift+b").unwrap()), "Ctrl+Shift+B");
        assert!(parse("Hyper+X").is_none());
        for b in BUILTIN {
            assert!(b.2.is_empty() || parse(b.2).is_some(), "{}", b.0);
        }
    }

    #[test]
    fn overrides_only_store_changes() {
        let mut m = Keymap::default();
        m.set("note.new", parse("Ctrl+N"));
        assert!(m.overrides.is_empty());
        m.set("note.new", None);
        assert_eq!(m.get("note.new"), None);
        m.set("note.new", parse("Ctrl+N"));
        assert!(m.overrides.is_empty());
    }
}
