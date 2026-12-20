---
"@listen-fire/evertrace": minor
---

How a rate limited request is waited out is now two settings, with today's numbers as the defaults: `retry_budget_seconds` (60, the most all the waiting on one request adds up to) and `rate_limit_wait_seconds` (2, the wait when Evertrace names none). A request that gives up now says the setting that raises the budget. Give them at connect with `--setting`.
