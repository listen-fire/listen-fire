---
"@listen-fire/movement-lang": patch
---

The checker narrows a field that may be absent where TypeScript does. A test through optional chaining (`t?.Score != null`, `exists(t?.Score)`) proves the field as well as the record it is read off.
