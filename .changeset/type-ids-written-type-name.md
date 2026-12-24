---
"@listen-fire/movement-lang": patch
---
A write shape in a catalog may say `displayName`: the name a type shows where its key is not it. A type a program can only write to has no position to carry the name, so a refused write to it now says the name, not the module's id. Absent: the key is the name, as before.
