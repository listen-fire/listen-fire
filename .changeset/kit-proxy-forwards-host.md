---
"@listen-fire/movement-lang": patch
"@listen-fire/engine": patch
"@listen-fire/engine-contracts": patch
---

`listen-fire modules test` now lets your fake see the address your module asked at, so a fake that answers with links to itself (GitHub's notifications do) leads the module back through the test's proxy instead of to a place the module will not send its token.
