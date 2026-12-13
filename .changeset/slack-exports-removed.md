---
"@listen-fire/slack": minor
---

Breaking, released with listen-fire 0.18: the module no longer exports `getSlackClient` and `slackLookupSettings`. A program that embeds listen-fire and imports them from `@listen-fire/slack` must build a client with `createSlackClient({ token, baseUrl, fetch, lookup })`, which takes the fetch it should send through, or call the module through its definition. `slackLookupSettings` read the environment; `lookupSettingsFrom(settings)` reads an install's settings (`lookup_timeout_ms`, `lookup_retries`, `lookup_failure_cache_ms`). Why: `slackLookupSettings` read the environment, which a module built as a file does not have, and a client held for the whole process could not take the host's fetch. The package still exports `createSlackClient` and `lookupSettingsFrom` for a program that embeds listen-fire.
