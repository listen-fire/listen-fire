---
"@listen-fire/handbook": patch
---

A listen declares the function it fires as a block (`fire Name { … }`) where its handler is used once, and fires a declared function by name where one is reused; a fallback is written `a ?? b` in place of `coalesce(a, b)`.

The handbook's core peer floor is 0.16.5: its programs use `fire Name { … }` and `??`, which a 0.16.4 core refuses.
