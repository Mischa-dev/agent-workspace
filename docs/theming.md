# Themes

Every part of the app's look is a theme: its colors, and a few choices such
as where the sidebar is and how an agent is drawn. Quiet (light and dark) is
the default. Workroom is a bright room in a dark frame, made for conversation;
Ledger is small, tight and ruled by hairlines; Paper is one warm sheet with a
book's titles. Desk puts everything on one screen; Studio and Arcade draw
agents as characters and chats as bubbles; Terminal is one typeface. The rest (Frame, Indigo, Midnight, Daylight, Evergreen, Graphite and the classic
palettes) change colors only. One click in Settings › Account › Appearance
puts a look on, and every choice below can be changed by itself after that.
The quick search window does it too: type a look's name, "dark" or "light".
Anyone can make their own theme there, or through the theme tools.

## What a theme is

A theme is one document, stored in the workspace it was made in:

```json
{
  "name": "Harbour",
  "format": 1,
  "light": { "base": "quiet", "tokens": { "accent": "#1f6f8b", "radius-md": "4px" } },
  "dark": { "base": "quiet-dark", "tokens": { "accent": "#6fc3df" } },
  "choices": { "corners": "round", "faces": "characters" },
  "css": ".aw-card { border-width: 2px; }"
}
```

- **`light` and `dark`** each start from a built-in theme of that scheme
  (`base`). They change any token (`tokens`). A token left out keeps the
  base's value. Which half shows follows the device, unless the person picks
  Light or Dark under Mode.
- **`choices`** are the parts of a look that aren't colors (below). A choice
  left out is the standard one, and someone wearing the theme can still
  change any of them for themselves.
- **`css`** applies in both modes. It loads after the app's own styles.
- **`name`** is only in files. Export writes it and Import reads it.

`apps/web/src/theme/contract.json` is the contract, and it is versioned by
`format`. It lists:

- the tokens and their groups: color, type, spacing, shape, depth and motion;
- the built-in themes;
- the choices and their options, the standard one first;
- the published part names;
- the functions and at-rules the CSS may use;
- the size limits.

The server (`apps/server/src/themes.rs`) and the web
(`apps/web/src/theme/contract.ts`) run the same checks on every theme.

## Tokens

Token values are colors, lengths, font stacks, shadows, durations and
easings. A value may use:

- `calc()`, `color-mix()` and the color functions;
- `var()` of another theme token.

A value can't contain `;`, braces, `<`, `>`, `\`, `@`, `!`, a comment or
`url()`.

A color token that other colors follow also moves the colors derived
from it, unless the theme sets those too. For example, `content-bg` moves
the hover and divider colors.

## Choices

| Choice | Options (the first is standard) | What it changes |
| --- | --- | --- |
| `shell` | `sidebar`, `desk` | A sidebar, or everything on one screen |
| `side` | `left`, `right` | Which side the sidebar is on |
| `home` | `list`, `one` | What needs you as a list, or one at a time |
| `chat` | `plain`, `bubbles` | How a chat between two looks |
| `faces` | `letters`, `characters` | What stands for an agent without a picture |
| `color` | `calm`, `vivid` | An agent's color on the agent only, or across the frame |
| `corners` | `standard`, `crisp`, `round` | How round everything is |
| `gap` | `standard`, `none`, `wide` | How much of the frame shows around the page |
| `font` | `standard`, `serif`, `mono` | The typeface for everything but code |
| `motion` | `calm`, `lively` | How much things move |

A look that isn't standard says so on `<html>`, as `data-chat="bubbles"`, so a
theme's CSS can follow it.

An agent's color is made from its id and is the same everywhere. A piece that
belongs to an agent carries it as `--who`, and CSS reads it as
`var(--who, var(--accent))`, with `var(--face-ink)` for text on it. The eight
colors are the `--face-*` tokens.

## Part names

The CSS styles the app through the published part names in the contract,
such as `.aw-shell`, `.aw-sidebar`, `.aw-card`, `.aw-btn` and `.aw-composer`.
It can also style the regions `[data-region="rail" | "sidebar" | "content"]`.

These names are kept stable from one version to the next. Other class names
can change without notice.

## What CSS can't do

A theme never loads anything from elsewhere. Themes are shared with a whole
workspace, so the checks refuse:

- `url()`, `image()`, `image-set()` and any function not on the list;
- `@import`, `@font-face`, `@namespace` and any at-rule other than `@media`,
  `@supports`, `@container`, `@layer` and `@keyframes`;
- backslash escapes, `<`, control characters, unbalanced brackets or quotes,
  and unclosed comments;
- more than 32 KB of CSS, or a document over 64 KB.

Fonts are named in the `font-*` tokens and must already be on the device.

## Sharing

- A theme belongs to whoever made it. Only they change it; anyone else
  duplicates it to make a variation.
- Someone who manages the workspace's settings can offer a theme to everyone
  in the workspace (`workspace_theme_set`). They can also withdraw an offered
  theme or delete it.
- Export saves a theme as a `.theme.json` file. Import makes a new theme of
  your own from one.

## Agent tools

`theme_list`, `theme_get`, `theme_create`, `theme_update` (with
`expectedVersion`), `theme_delete` and `workspace_theme_set`. They are the
same operations the Appearance page runs.

## Keeping the app themeable

`apps/web/src/theme/contract.test.ts` holds these rules:

- Every token in the contract is defined in `tokens.css`.
- Every part name is styled somewhere in the app's CSS.
- No CSS outside `tokens.css` writes a color out, unless its line says why
  with `/* design-exception: … */`.
- Every block in the shared pieces (`src/ui`, `src/pieces`) is a published
  part, or is listed as unpublished with a reason.

A new piece gets its part name in `contract.json`. Renaming a part is a new
contract `format`. A new choice goes in `contract.json` and
`src/theme/looks.ts`, with its CSS keyed on the attribute; what only a
non-standard choice needs loads with it (`shell/LookExtras.tsx`).
