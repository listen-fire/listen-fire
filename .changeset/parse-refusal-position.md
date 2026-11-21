---
"@listen-fire/movement-lang": patch
"@listen-fire/engine": patch
---

A source that does not parse is refused at its line and column, as data. The Rust checker's refusal carries `loc` (`{ error: { message, loc: { line, col } } }` from the artifact), `RustCheckRefused` has `loc` (absent for a snapshot that does not load), and the engine's `MOVENG_PARSE` from `parsePinned` and `checkPinnedInRust` carries `{ loc }` as its details. It is still a refusal, and its message is unchanged.
