# Zenne

Native Rust/egui markdown vault (an Obsidian replacement). Light and fast is the point:
keep dependencies lean and keep heavy work off the UI thread.

## UI rules

- **Pop-up windows (modals) close on a click outside them** (and on Escape), for every
  modal: dialogs, quick open, settings, anything new. Use egui's `ModalResponse::should_close()`.
- **If the modal holds unsaved changes, ask first**: set `App::confirm` so the
  "Discard changes?" window (`shell::confirm_window`) appears instead of closing. Clicking
  outside that confirm means "keep editing". A modal with nothing to lose (e.g. a search
  box) just closes.
- Settings edits (including theme colours and key bindings) are a live preview until *Done*;
  *Discard* reverts them. Actions that create or delete files (duplicate/import/delete a theme,
  turn a plugin on or off) take effect at once.
- Never hard-code a shortcut in UI text: read it from the key map (`self.keys.label(id)`),
  since every key can be rebound. New actions get a command id in `keys::BUILTIN`.
- Never hard-code colours: use `theme::th()` fields so all themes (dark and light) work.
- Style: graphite + one teal accent, hairlines rather than cards (see `src/theme.rs`).
- Test the GUI on an isolated Xephyr display (`Xephyr :9 -screen 1240x800 -dpi 96`; other
  sizes gave mismatched pointer scaling), never on the main desktop, and with
  `XDG_CONFIG_HOME`/`XDG_CACHE_HOME` pointing at a scratch folder so the user's real config,
  plugins and themes are untouched.

## Plugins

- The Lua API is documented in `docs/plugins.md`; keep it in step with `src/plugins/api.rs` and
  `ui.rs`. The doc's last example is run by a test.
- Bundled plugins live in `plugins/<id>/plugin.lua` and are compiled in (`BUNDLED` in
  `src/plugins/mod.rs`). They're installed once and updated only while the user hasn't edited them.
