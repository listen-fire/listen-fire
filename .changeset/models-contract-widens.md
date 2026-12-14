---
"@listen-fire/engine-contracts": minor
"@listen-fire/module-runtime": patch
"@listen-fire/models": patch
---

The models slot's `models.call` carries what listen-fire's built in client does, as optional fields inside adapter protocol 2. The request may carry `blocks` (`[{ text, cacheBreakpoint? }]`, beside `userMessage`, which may be left out when `blocks` is sent) and `maxContinuations`; listen-fire always sends `maxTokens`. The answer may carry `truncated`, `continuations` and `effortSteppedDown: { from, to }`. A module that sends or reads none of them is answered as before. The conformance suite gains a case that sends blocks.

A sent `maxTokens` no longer means "do not continue": a models module continues a cut off reply up to `maxContinuations` times and answers `truncated: true` if it is still cut off. A models module written by others that ignores both returns a cut off reply that nothing flags.
