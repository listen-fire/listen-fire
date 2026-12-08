---
"@listen-fire/module-kit": patch
"@listen-fire/engine-contracts": patch
---

`module-kit` exports `WriteNotAppliedError` (the vendor refused the write, or it never reached the vendor: sending it again is safe) and `WriteMayHaveAppliedError` (the write may have been applied: sending it again may apply it twice). A served module answers them as `write_not_applied` and `write_may_have_applied` (not retryable), and a write error under a module's own wrapping error keeps its code. `engine-contracts` holds the two codes.
