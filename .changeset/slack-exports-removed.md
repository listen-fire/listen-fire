---
"@listen-fire/slack": minor
---

Breaking, released with listen-fire 0.18: the module no longer exports `getSlackClient` and `slackLookupSettings`. A program that embeds listen-fire and imports them from `@listen-fire/slack` must build a client with `createSlackClient({ token, baseUrl, fetch, lookup })`, which takes the fetch it should send through, or call the module through its definition. `slackLookupSettings` read the environment; `lookupSettingsFrom(settings)` reads an install's settings (`lookup_timeout_ms`, `lookup_retries`, `lookup_failure_cache_ms`). Why: the module is built as a file, and nothing can import from a file; the client is made from the host's fetch, which a process-wide client could not take.
