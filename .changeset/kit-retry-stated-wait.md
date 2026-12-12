---
"@listen-fire/module-kit": minor
---

`retryingFetch` takes a new option, `askedWaitSeconds`, for a service that says how long to wait somewhere other than the `Retry-After` header, such as a field in the body of its "slow down" answer. The module gives it a function that reads the answer and returns the seconds. The kit then waits that long, with the same limits as for a header: at least 1 second, at most 120, and a wait past the retry budget fails the call at once. The function is asked only when the answer has no `Retry-After`, and it reads a copy, so the caller can still read the answer. A module that does not give it behaves as before.
