---
"@listen-fire/affinity": minor
---

A read of a record's `Interactions` asked Affinity for the last 364 days only, and returned that year as if it were everything. It now reads back in windows of 364 days (the most Affinity takes in one request), `interaction_windows` of them (a new setting, default 5), and fails naming the setting when the oldest of them still holds an interaction. A year with none does not end the read. It also follows Affinity's `next_page_token`, which it ignored, and fails naming the new setting `interaction_pages` (default 20) or a token given twice. Give a setting at connect with `--setting`.

### Breaking

- A read of `Interactions` that returned the last year now returns five years, or fails. It makes 20 requests (4 for each window) where it made 4.
- A record with an interaction in its fifth year back fails the read until `interaction_windows` is raised, even when nothing is older.
