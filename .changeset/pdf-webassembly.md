---
"@listen-fire/pdf": patch
---

listen-fire now runs `pdf.render` inside itself as a WebAssembly module, so a project that connects `@lf/pdf` no longer needs Node to run it. The PDF it draws is the same bytes as before. For code that imports the module's writer, `renderPlainTextPdf` now answers its `bytes` as a `Uint8Array` instead of a Node `Buffer`. Calling `.toString('base64')` on those bytes no longer gives base64 (it gives numbers separated by commas), so wrap them in `Buffer.from(bytes)` first.
