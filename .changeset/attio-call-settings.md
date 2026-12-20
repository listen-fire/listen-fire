---
"@listen-fire/attio": minor
---

Three more numbers of the Attio module are settings, with today's number as the default: `retry_attempts` (5 tries of one request, waiting 1, 5, 25 and 125 seconds between), `upload_attempts` (5 names an uploaded file is tried under) and `schema_cache_seconds` (600, how long the objects, lists, attributes and options read from Attio are kept). A request or an upload that runs out of tries now says the setting that raises the number. Give them at connect with `--setting`.
