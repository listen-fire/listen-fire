---
"@listen-fire/dealroom": minor
---

Four numbers of the Dealroom module are now settings, with today's number as the default: `poll_pages` (20 pages of rounds a poll reads), `retry_budget_seconds` (90), `rate_limit_wait_seconds` (1) and `request_interval_ms` (250). A request that gives up after its waits now says the setting that raises the budget. Give them at connect with `--setting`.
