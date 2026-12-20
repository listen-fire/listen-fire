---
"@listen-fire/slack": minor
---

Four numbers of a call are now settings, with today's number as the default: `rate_limit_wait_seconds` (120) and `rate_limit_waits` (3) for how long and how often a run's call sits out Slack's rate limit, `refused_token_seconds` (30) for how long a token Slack refused is not sent again, and `cache_seconds` (60) for how long the users, a channel and its members are kept. A rate limit the call does not wait out now names the setting that raises it. Give them at connect with `--setting`.
