# Brand packs

A design made from one of the built-in artifact templates (a poll, a form,
a what-if, options to compare, a blank page) takes a `brand` beside its
other inputs: a name, a logo, colours, a font and a corner radius. Two packs
are built in, and `artifact_template_list` describes both:

- `workspace` (the default) follows the look of the workspace of whoever
  opens the design, light or dark.
- `generic` is a fixed neutral look for a design shown outside the
  workspace.

A file here is a brand of your own to start from. It is not part of the
app and nothing reads this folder: copy the values into the `brand` input
of `artifact_create`, or into the "Look" fields when you make an artifact
from a template in the web app.

| File | What it is |
|---|---|
| [`home-style.json`](home-style.json) | A warm, serif, paper-like look, as an example of a brand that is not the workspace's own. It names no person, address or account, and it needs nothing else installed. Change `name` to yours. |

## Using one

```json
{
  "title": "Which weekend suits you?",
  "template": {
    "key": "poll",
    "inputs": {
      "question": "Which weekend suits you?",
      "choices": [
        { "id": "first", "label": "The first" },
        { "id": "second", "label": "The second" }
      ],
      "brand": { "pack": "generic", "name": "Home", "accent": "#9a3412", "font": "serif" }
    }
  }
}
```

To show a logo, send the picture in `files` and name its path in
`brand.logo`.

## What is checked

- Colours are `#rgb` or `#rrggbb`. Anything else is refused, so a brand
  can't carry styles of its own.
- A brand that sets the page's colours says which `scheme` they were
  chosen for (`light` or `dark`), so the design reads the same in a light
  and a dark app.
- Text must stand out from the page (4.5 to 1), and the text on the accent
  colour from the accent (3 to 1). A brand that fails says which value to
  change.
- `font` is one of `system`, `serif`, `rounded` and `mono`: fonts every
  device already has. A design never loads a font from another site.

A brand changes how a design looks and nothing else: it can't add a
script, read anything or grant access.
