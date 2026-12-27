---
"@listen-fire/engine": patch
---
A run given no `seed` draws from one made from an id its host's `ids.mint` gives as the segment opens, as a run given no `firedAt` is pinned to its host's `clock.now`. The engine reads no randomness of its own, so a recorded run draws the same numbers again.
