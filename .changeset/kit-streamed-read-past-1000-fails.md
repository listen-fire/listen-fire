---
"@listen-fire/module-kit": minor
---

A module that answers a walk with a stream only (`iterateRelated`, no `iterateRelatedPage`) was read one page of at most 1,000 items, and a longer walk came back as its first 1,000 with a line in the module's own log. The read now fails with `bad_request` (not retried), naming the module and the walk, and saying the 1,000 cannot be raised by a setting: the kit has none for it. A module that answers `getRelated` or `iterateRelatedPage` is not affected, and the `warn` option of `createAdapterProtocolHandler`, which only this line used, is gone.

### Breaking

- A stream only module whose walk held more than 1,000 items now fails the read where it used to return 1,000 of them. Give the module `iterateRelatedPage`.
