---
"@listen-fire/slack": minor
"@listen-fire/fake-channels": patch
---

The Slack module no longer uses `@slack/web-api`. Every Slack call is a plain form POST through the host's fetch, so a host that counts or limits requests sees them all. The calls send what the library sent: the same path, the same form body (a value that is not text, a number or a boolean as JSON, blocks included) and the same `Authorization`, `Content-Type` and `Accept` headers. A test holds the table of 18 requests recorded from the library. The `User-Agent`, `Accept-Encoding` and `Connection` headers are the host's fetch's now.

- A refusal by Slack is a `SlackApiError` with code `slack_webapi_platform_error` and Slack's whole answer under `data`, as the library's error had. A status other than 200 and a rate limit are `SlackApiError`s too.
- The ordinary client waits the `Retry-After` of a 429 through the module kit's retry and asks again. A read is tried up to 4 times in all, waiting at most 20 seconds in all; the library tried up to 10 times over about half an hour. A write is sent again only after a 429 or when the connection was never made; one that failed any other way says it may have been applied.
- The bounded client a delivery's lookups use keeps its behaviour: a time limit (2 seconds), no retries unless the operator asks, a rate limit fails at once, a failure is kept for 5 seconds. The cache keeps its time per method and its sharing of calls in flight.
- A request error's text differs from the library's.
