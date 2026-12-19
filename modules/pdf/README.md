# @lf/pdf

A plugin that draws text as a PDF file: `pdf.render(text)`.

## Install

```
listen-fire add @lf/pdf
```

It has no credential and no settings, so there is nothing to connect. The module reaches no host.

## Use

```
import { `@lf/pdf` as pdf } from plugins

function render(run: <manual-[:Invocations]->>) {
  doc = pdf.render("Quarterly update", { name: "update" })
  if (doc == null) { fail("render answered no file") }
}

listen to manual-[:Invocations]-> fire render
```

`pdf.render` answers a file, which a write to a file field can carry: `File: pdf.render(text)`. It takes these options:

| option | default | what it sets |
|---|---|---|
| `pageSize` | `"a4"` | the page, `"a4"` or `"letter"` |
| `margin` | 30 | the margin on every side in points, a whole number from 0 to 200 |
| `name` | `movement-artifact.pdf` | the file's name; `.pdf` is added when it is missing |

- Line breaks and tabs are kept, and long lines wrap at the page edge.
- The writer draws Helvetica, so it draws Latin-1 text and the Windows-1252 punctuation. Any other character prints as `?`, and the run carries a warning that lists the first ten. `web.render` from `@lf/web` draws any text a browser's fonts cover.
- The same text and options give the same bytes.
- The call costs nothing.

## Licence

Apache License 2.0 (the `license` field of `package.json`).
