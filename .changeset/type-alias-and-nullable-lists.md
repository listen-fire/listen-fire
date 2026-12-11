---
"@listen-fire/movement-lang": patch
"@listen-fire/engine": patch
"@listen-fire/engine-contracts": patch
---

`type` names any type, as TypeScript's alias does (`type Score = <number | null>`, then `<Score[]>`), and a list whose members may be absent is written `<(number | null)[]>`. Such a list no longer fits `<number[]>` in a typed variable, an argument or a `return`: declare `<(number | null)[]>`, or keep the members that are present with `filter(xs, (x) => x != null)`. `| null` now follows a record type written out and a union of records, and written choices go in place, `s: <"Seed" | "Series A"> = …`. The parsed program gains a `nullable` and a `choices` kind of written type, `nullable` on a union, and `type` on a `type` declaration that names anything but written choices.
