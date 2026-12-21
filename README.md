# Zenne

A fast, native markdown vault in Rust (egui). Plain `.md` files on disk, Obsidian-style `[[wikilinks]]`.

    cargo run --release -- ~/Notes     # or run without a path to pick one

Layout: a menu bar (File, View, Plugins, Help) runs along the top. An icon rail on the left
switches the left sidebar (Files, Search, plugin panels) and the centre view (Graph, Mind map);
Settings sits at the bottom of the rail. The right sidebar has *Note* (Edit / Preview, outline,
word count), *Git* and plugin tabs. The status bar shows the branch, changes and conflicts.
**View** has zoom, the sidebar and status bar toggles, the centre views and the theme; the
layout is remembered. Pop-up windows close when you click outside them, and ask first if they
hold unsaved changes.

## Writing

- **Right-click** in the editor for cut / copy / paste, formatting (bold, italic,
  strikethrough, inline code, link: each toggles), *Turn into* (heading, list, to-do, quote,
  plain text) and *Insert*. On a `[[link]]` it also offers to open it.
- **`/` menu**: type `/` at the start of a word for a list of blocks (headings, lists, to-do,
  quote, callout, code block, table, divider, link, note link, image, date, time). Keep typing
  to filter; ↑/↓ and Enter or Tab pick, Escape closes.
- **Git** behaviour is set in *Settings → Git*: turn it off entirely, auto-sync interval,
  pull on open, push after every commit, rebase or merge when pulling, the default commit
  message (`{count}`, `{date}`, `{time}`), and this vault's commit name, email and remote.

## Customizing

- **Keys**: every shortcut can be changed in *Settings → Keys* (click a key, press the new one;
  clashes are flagged). Changes are stored in `~/.config/zenne/keys`.
- **Themes**: Graphite (default), Dark and Light built in; your own are `.theme` text files you
  can edit with colour pickers, copy, import or drop on the window. See [docs/themes.md](docs/themes.md).
- **Plugins**: Lua 5.4 plugins add commands, file viewers, sidebar panels, canvases with
  mouse and keyboard input, images, and background or terminal processes. Turn them on in
  *Settings → Plugins*. See [docs/plugins.md](docs/plugins.md).
- **PDF viewer**: ships as a plugin (`plugins/pdf-viewer`). PDFs in the vault show up in the
  tree and open in the centre; pages render on demand with `pdftoppm` (poppler-utils) and are
  cached in `~/.cache/zenne/pdf-viewer`.

Default keys (all changeable):

| Shortcut | Action |
|---|---|
| Ctrl+N | New note (in the current note's folder) |
| Ctrl+O | Quick open; type a new name + Enter to create |
| Ctrl+Shift+F | Search the text of every note (left sidebar); Enter opens the note with the match selected |
| Ctrl+Shift+E | Files sidebar |
| Ctrl+B / Ctrl+Shift+B | Toggle the left / right sidebar |
| Ctrl+E | Toggle edit / preview |
| Ctrl+M | Mind map of the current note (headings + lists) |
| Ctrl+G | Graph of the whole vault |
| Ctrl+S | Save (it also autosaves after typing stops) |
| Ctrl+I / Ctrl+K | Italic / insert link (bold, strikethrough, code and "insert block" can be bound too) |
| Ctrl+click | Follow a `[[link]]` in the editor (creates the note if missing) |
| F5 | Rescan the vault after outside changes |
| Ctrl+= / Ctrl+- / Ctrl+0 | Zoom in / out / reset |
| Ctrl+, | Settings: fonts, zoom, text size, line width, git auto-sync, theme, keys, plugins |
| Ctrl+Shift+G | Git tab of the right sidebar: commit, sync, pull, push, changed files, diff of the open note |

Tree: right-click for new / rename / trash, drag to move. Renaming a note rewrites `[[links]]` to it.
Deleted files go to `<vault>/.trash`.

Fonts are any installed system font. A variable font without a separate bold file is drawn bold
for headings via its weight axis. Settings live in `~/.config/zenne/settings` (copied once from the old `~/.config/file-vault`).

Git runs the `git` CLI, so your SSH keys and credential helpers apply; it never prompts for a password.
Pull uses `--rebase --autostash`. If it conflicts, the **Conflicts** screen opens: each clashing block is
shown side by side (yours / incoming) and resolved with one click (either side, both in either order, or
your own text), then *Mark resolved* and *Finish pull*. *Abort pull* puts everything back as it was.
Commit, sync and auto-sync wait while a pull is unfinished.

Search keeps an in-memory inverted index (terms interned once, 8-byte postings; note text is not held
in memory). It is built in the background, then updated per save, and on rescan only files whose
modification time changed are re-read. Ranking is BM25 with boosts for the note name and headings.
Words are ANDed, the word being typed matches as a prefix, misspellings fall back to edit distance
(swapped letters count as one edit), `"quoted phrases"` match exactly and `-word` excludes.
Typical queries take tens of microseconds; `cargo test --release bench -- --ignored --nocapture`
measures a synthetic 5000-note vault.

Layout: `vault.rs` (disk, index, links) · `tree.rs` (sidebar) · `editor.rs` (highlighting, preview) ·
`mindmap.rs` · `graph.rs` · `theme.rs` (palettes, theme files) · `keys.rs` (commands, key map) ·
`fonts.rs` · `settings.rs` · `git.rs` · `search.rs` (full-text index) · `conflict.rs` (conflict screen) ·
`shell.rs` (menu bar, rail, sidebars, status bar, discard confirm) · `prefs.rs` (settings window) ·
`panels.rs` (git panel, background polling) · `plugins/` (Lua host: `api.rs` the `zenne` table,
`ui.rs` widgets/canvas/images, `proc.rs` processes and ptys) · `main.rs` (app state, layout, dialogs).
