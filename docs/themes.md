# Zenne themes

Zenne ships with **Graphite** (the default), **Dark** and **Light**. Switch from
**View → Theme**, or edit in **Settings → Theme**.

Your own themes are `.theme` files in `~/.config/zenne/themes/`. To make one, pick a theme in
Settings → Theme and press **Duplicate**: the copy can be renamed and every colour edited, with
a live preview. *Done* saves it, *Discard* reverts it.

## Sharing

A theme is one small text file, so share it any way you like:

- **Copy** in Settings → Theme puts the theme's text on the clipboard. Paste it in a chat or a gist.
- **Import** takes pasted theme text and installs it.
- Drop a `.theme` file on the Zenne window to install it and switch to it.
- **Folder** opens the themes folder.

## The file

```
# Zenne theme. Colours are #rrggbb, or #rrggbbaa with transparency.
name = Dusk
dark = true

bg          = #1b1626    # Background
panel       = #221c2f    # Sidebars & dialogs
raised      = #2c2540    # Inputs
strong      = #3a3150    # Strong borders
muted       = #6f6787    # Hint text
body        = #9a92b0    # Body text
secondary   = #bcb5cf    # Secondary text
text        = #ebe7f3    # Text
bright      = #ffffff    # Headlines
accent      = #c792ea    # Accent
accent_text = #ddbdf2    # Accent text
line        = #ffffff14  # Hairlines
border      = #ffffff1e  # Borders
hover       = #ffffff0a  # Hover
selected    = #ffffff14  # Selected
red         = #e08f8f    # Errors

h1          = #7cc9bb    # Heading 1
h2          = #8fb4e8    # Heading 2
h3          = #c3a6e8    # Heading 3+
bold        = #e8c08f    # Bold
italic      = #e0a3c4    # Italic
code        = #e6a57e    # Inline code
quote       = #9fc79a    # Quotes
keyword     = #c49ae8    # Code keywords
string      = #a3d18f    # Code strings
number      = #e8b07c    # Code numbers
func        = #7fb6e8    # Code functions
type        = #7cc9bb    # Code types
comment     = #6f6787    # Code comments
```

- `dark` says whether the theme is dark or light (`true` / `false`); it picks the base styling.
- Leave out any colour to keep the default (Graphite for dark themes, Light for light ones). A
  theme can be as short as `name = Mine` and `accent = #ff8800`; the accent text colour then
  follows the accent.
- The last group colours notes: headings, bold, italic, inline code and quotes in the editor
  and the preview, and the parts of fenced code blocks. For plain, uncoloured notes set them
  to your `text` / `bright` colours.
- Comments start with `#` at the start of a line, or ` #` after a value.
- The same names work as colours in plugins (`color = "accent"`), so plugins follow your theme.
