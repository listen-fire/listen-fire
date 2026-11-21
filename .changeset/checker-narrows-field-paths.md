---
"@listen-fire/movement-lang": patch
---

The checker narrows a field that may be absent where TypeScript does. A test through optional chaining (`t?.Score != null`, `exists(t?.Score)`) proves the field as well as the record it is read off. A call to the right of a test (`a != null && f(a.Name)`, `a == null || f(a.Name)`, a conditional's arm) is checked under what the test proved, and so is an index read in an `if` condition (`l[0] != null && l[0].Name == "x"`). A test proves a path (`c.Previous.Stage != null`), past records held in fields and through a name a held record is bound to (`a = c.Previous`).
