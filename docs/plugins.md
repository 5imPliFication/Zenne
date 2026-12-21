# Writing Zenne plugins

A plugin is a folder in `~/.config/zenne/plugins/` with a `plugin.lua` inside. Zenne runs it
with Lua 5.4 once you turn it on in **Settings → Plugins** (or **Plugins → Manage plugins…**).
Each plugin gets its own Lua state and a global `zenne` table. To share a plugin, share its
folder.

```
~/.config/zenne/plugins/
  word-goal/
    plugin.lua        -- entry point
    util.lua          -- require "util" finds files in the plugin's folder
```

The first `-- key: value` comment lines are read without running the plugin, for the list in
Settings:

```lua
-- name: Word goal
-- version: 1.0.0
-- description: Shows progress towards a daily word count in the status bar.
```

Plugins run on your computer with your permissions (they can read files and start programs).
Only turn on plugins you trust. A plugin call that runs longer than 3 seconds is stopped with an
error, so a runaway loop can't freeze the app. Errors are shown in Settings → Plugins and where
the plugin draws. `print(...)` writes to Zenne's stderr with the plugin's name in front.

After editing a plugin, press **Reload** next to it in Settings → Plugins.

The PDF viewer that ships with Zenne (`plugins/pdf-viewer/plugin.lua` in the source) is a
complete example: a file opener, a toolbar, background processes, images and a command.

## What a plugin can add

### Commands: `zenne.command { id, title, key, run }`

Shown in the **Plugins** menu and in **Settings → Keys**, where users can rebind them.
`key` is a default shortcut such as `"Ctrl+Shift+H"`, `"Alt+F2"` or `"F7"` (optional).

```lua
zenne.command {
  id = "stamp", title = "Insert timestamp", key = "Ctrl+Shift+T",
  run = function() zenne.insert(os.date("%Y-%m-%d %H:%M")) end,
}
```

### File types: `zenne.opener { extensions, open }`

Files with these extensions appear in the file tree, and `[[name.ext]]` links open them.
`open(path)` returns a *view*: a table with a `draw(self, ui)` method, called every frame while
the file is shown in the centre. Optional: `title` (shown in the header) and `close(self)`
(called when the view goes away: stop processes there).

```lua
zenne.opener {
  extensions = { "csv" },
  open = function(path)
    local view = { title = path:match("[^/]+$"), rows = {} }
    for line in io.lines(path) do table.insert(view.rows, line) end
    function view:draw(ui)
      ui:scroll(function(ui)
        for _, r in ipairs(self.rows) do ui:label(r, { mono = true }) end
      end)
    end
    return view
  end,
}
```

### Sidebar panels: `zenne.panel { id, title, side, icon, draw }`

`side = "left"` (default) adds a button to the icon rail; `"right"` adds a tab next to
Note and Git. `icon` is a letter or symbol (the title's first letter if the font can't draw it).
`draw(ui)` is called every frame while the panel is open.

### Events: `zenne.on(event, function(arg) ... end)`

| Event | Argument | When |
|---|---|---|
| `"open"` | note path | a note was opened |
| `"save"` | note path | a note was saved |
| `"vault"` | vault path | a vault was opened |

### Status bar: `zenne.status(text)`

Sets (or with `nil` clears) this plugin's text on the right of the status bar.

## The app

| Function | Returns / does |
|---|---|
| `zenne.vault()` | vault folder, or nil |
| `zenne.note()` | path of the open note, or nil |
| `zenne.text()` | text of the open note, or nil |
| `zenne.set_text(s)` | replace the open note's text (saved like typing) |
| `zenne.insert(s)` | insert at the editor's cursor |
| `zenne.open(path)` | open a note or file (paths may be relative to the vault) |
| `zenne.files(ext?)` | every file in the vault, or those with extension `ext` |
| `zenne.notify(s)` | a short message in the status bar |
| `zenne.theme()` | the current colours as `#rrggbb[aa]` strings, plus `dark` |
| `zenne.repaint(ms?)` | draw again (after `ms`): for polling and animation |
| `zenne.plugin_id`, `zenne.plugin_dir`, `zenne.api_version` | about this plugin (API version 1) |

Wherever a colour is expected you can pass a theme name (`"text"`, `"muted"`, `"accent"`,
`"accent_text"`, `"panel"`, `"raised"`, `"line"`, `"red"`, ... see [themes.md](themes.md)) so
the plugin follows the user's theme, or a literal `"#rrggbb"` / `"#rrggbbaa"`.

## Files and programs

Lua's own `io` and `os` libraries are available. Zenne adds:

| Function | Returns / does |
|---|---|
| `zenne.stat(path)` | `{ size, mtime, dir }` or nil |
| `zenne.cache_dir()` | a folder for this plugin's cache (`~/.cache/zenne/<id>`), created on demand |
| `zenne.hash(s)` | a stable 16-hex-digit hash, for cache keys |
| `zenne.now()` | seconds since 1970, with fractions |
| `zenne.exec(cmd, args?, cwd?)` | runs to completion, returns `stdout, exit_code, stderr` (`nil, nil, err` if it couldn't start). **Blocks the UI**: only for quick commands. |
| `zenne.spawn { cmd, args, cwd, env, pty, cols, rows }` | starts a process in the background, returns a process object |
| `zenne.open_external(path_or_url)` | opens it with the system's default app |

A process object (from `spawn`) never blocks:

| Method | |
|---|---|
| `p:read()` / `p:read_err()` | output since the last call (`""` when nothing new) |
| `p:write(s)` | send to its input; returns false if closed |
| `p:close_stdin()` | end of input |
| `p:running()`, `p:exit_code()` | state (`exit_code` is nil while running) |
| `p:kill()`, `p:pid()` | |
| `p:resize(cols, rows)` | terminal size, for `pty = true` |

New output makes Zenne redraw, so reading in `draw` is enough. With `pty = true` the program
runs in a pseudo-terminal (`TERM=xterm-256color`), which is what a terminal emulator plugin
needs. Processes are killed when the object is garbage-collected or the plugin is turned off.

## Drawing: `ui`

`draw` functions get a `ui` that is valid only during that call. Widgets return what the user
did this frame.

| Method | Returns |
|---|---|
| `ui:label(text, opts?)` | clicked. opts: `color`, `size`, `mono`, `strong`, `italic`, `wrap = false` |
| `ui:heading(text)` | |
| `ui:button(text, opts?)` | clicked. opts: label opts, `primary`, `frame = false`, `enabled`, `tooltip` |
| `ui:link(text)` | clicked |
| `ui:selectable(text, selected)` | clicked |
| `ui:checkbox(text, value)` | new value |
| `ui:slider(value, min, max, opts?)` | new value. opts: `step`, `suffix` |
| `ui:input(text, opts?)` | new text, enter pressed. opts: `hint`, `id`, `width`, `multiline`, `mono`, `focus` |
| `ui:markdown(text)` | renders markdown |
| `ui:image(img, w, h, opts?)` | clicked. opts: `border = true` or a colour |
| `ui:separator()`, `ui:space(px)`, `ui:spinner()` | |
| `ui:horizontal(fn)`, `ui:vertical(fn)`, `ui:centered(fn)`, `ui:right(fn)` | layout: `fn(ui)` draws inside |
| `ui:scroll(fn, opts?)` | scroll area. opts: `id`, `horizontal`, `bottom` (stick to bottom), `height` |
| `ui:available()` | width, height left |
| `ui:set_width(w)` | |
| `ui:next_visible(h)` | whether something `h` tall drawn next is on screen: skip work for the rest |
| `ui:pixels_per_point()` | screen scale, to render images at full sharpness |
| `ui:canvas(w, h, opts?)` | a canvas (below). opts: `id` (keeps keyboard focus stable) |

### Canvas

For anything widgets can't do: games, diagrams, a terminal, a video frame. Coordinates are in
points from the canvas's top-left corner.

| Method | |
|---|---|
| `c:size()` | width, height |
| `c:rect(x, y, w, h, color, radius?)`, `c:stroke_rect(x, y, w, h, color, width?, radius?)` | |
| `c:line(x1, y1, x2, y2, color, width?)`, `c:path({x1, y1, x2, y2, ...}, color, width?, closed?)` | |
| `c:circle(x, y, r, color)`, `c:stroke_circle(x, y, r, color, width?)` | |
| `c:text(x, y, s, opts?)` | width, height. opts: `color`, `size`, `mono`, `align` (`"center"`, `"right"`, `"left-center"`, ...) |
| `c:measure(s, opts?)` | width, height without drawing |
| `c:image(img, x, y, w, h)` | |
| `c:pointer()` | `{ x, y, inside, down, clicked, double_clicked, secondary_clicked, dragging, dx, dy, scroll_x, scroll_y }` |
| `c:focused()`, `c:focus()` | keyboard focus (a click on the canvas focuses it) |
| `c:keys()` | while focused: this frame's input, taken so the editor doesn't also see it. A list of `{ text = "a" }` for typed text, or `{ key = "Enter", ctrl, shift, alt }` for keys. Tab, arrows and Escape go to the canvas too. |

### Images

| Function | |
|---|---|
| `zenne.load_image(path)` | decodes a PNG in the background; draws once ready |
| `zenne.image(w, h, rgba)` | from raw RGBA bytes (a Lua string, `w*h*4` long) |
| `img:ready()`, `img:error()`, `img:size()` | |
| `img:update(w, h, rgba)` | replace the pixels, e.g. one video frame per call |

For other formats, convert with an external tool (for example `ffmpeg` can write raw RGBA frames
to a pipe that you read with `p:read()`).

## A complete small plugin

```lua
-- name: Word goal
-- version: 1.0.0
-- description: Daily word goal in the status bar.

local GOAL = 500

local function update()
  local text = zenne.text()
  if not text then zenne.status(nil) return end
  local words = select(2, text:gsub("%S+", ""))
  zenne.status(string.format("%d / %d words", words, GOAL))
end

zenne.on("open", update)
zenne.on("save", update)
zenne.command { id = "goal-up", title = "Raise word goal", run = function()
  GOAL = GOAL + 100
  update()
end }
```
