---
"@listen-fire/dropbox": patch
---

A Dropbox write that fails with any answer other than a 4xx (a 501, a redirect, a 5xx) now says the write may have been applied, so it is not sent again. Before, it was a plain error, which the engine treats as retryable and could send twice. A 4xx still says not applied. A failed answer whose body cannot be read keeps the kind its status decided, and its message says the body could not be read.
