---
"@listen-fire/slack": minor
---

Breaking, released with listen-fire 0.18: the three environment variables that bound a delivery's lookups are module settings, and the module reads no environment variable. `SLACK_LOOKUP_TIMEOUT_MS` is the setting `lookup_timeout_ms` (default 2000), `SLACK_LOOKUP_RETRIES` is `lookup_retries` (default 0) and `SLACK_LOOKUP_FAILURE_CACHE_MS` is `lookup_failure_cache_ms` (default 5000). Set them when connecting: `listen-fire connect @lf/slack --setting lookup_timeout_ms=3000`. A value that is not a whole number in range is still the default. A variable set in the environment now does nothing. Why: a module built as a WebAssembly file has no environment to read.
