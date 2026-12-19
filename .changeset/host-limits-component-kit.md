---
"@listen-fire/module-kit": minor
---

A component that declares `hostLimits` now has each of its web requests counted by listen-fire against the limits the module declares, where before listen-fire refused such a component by name. The kit reads the one new refusal. When listen-fire holds a request at the module's limits for the longest wait (120 seconds) and finds no place, or its limiter fails, the component's `fetch` throws a `FetchFailure` with the code `LF_LIMIT_REACHED`. The request was not sent.

`LIMIT_REACHED_CODE` and `isLimitReached` are exported from `retry_fetch`. `retryingFetch` never sends the request again, since listen-fire has already waited. A read fails with the error as it is. A write fails with `WriteNotAppliedError`, because the request never reached the vendor.

Nothing changes for a component that does not declare `hostLimits`, or for a module served by Node.
