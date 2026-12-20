---
"@listen-fire/affinity": minor
---

A read of a record's `Interactions` asked Affinity for the last 364 days only, and returned that year as if it were everything. It now reads back in windows of 364 days (the most Affinity takes in one request), until a window holds none, and fails naming the new setting `interaction_windows` (default 5 windows) when it is still finding interactions past them. It also follows Affinity's `next_page_token`, which it ignored, and fails naming the new setting `interaction_pages` (default 20) or a token given twice. Give a setting at connect with `--setting`.

### Breaking

- A read of `Interactions` that returned the last year now returns every window back to the first empty one, or fails. It makes at least 8 requests (the first window and the empty one) where it made 4. A year with no interaction in it ends the read, so an interaction older than a whole empty year is not read.
