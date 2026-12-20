---
"@listen-fire/airtable": minor
---

Six numbers of the Airtable module are now settings, with today's number as the default: `webhook_pages` (1000 pages of a webhook's changes a ping reads), `retry_attempts` (5) and `retry_budget_seconds` (45) for how a failed request is tried again, and `schema_cache_seconds` (600), `schema_reread_seconds` (60) and `schema_evidence_reread_seconds` (30) for how long base and table names are kept. A value outside its range fails by the setting's name. Give them at connect with `--setting`.
