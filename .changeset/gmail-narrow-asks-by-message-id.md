---
"@listen-fire/gmail": minor
---

A listen with a `Query` looked for each new message in the first 5 pages (500 results) of its own search, and a message it did not find there was dropped as excluded 15 minutes later, even when the search was only longer than 5 pages. A message the first pages do not show, with more pages unread, is now asked about by itself (a search for its Message-ID, or for the second Gmail received it when it has none), so a message is dropped only when the search really excludes it or it has been deleted. The two numbers are now settings: `narrow_pages` (default 5) and `pending_grace_seconds` (default 900, from 300 to 86,400). Give them at connect with `--setting`.

### Breaking

- A listen on a broad query now makes two more requests for each new message the first 5 pages do not show. A message that used to be dropped for lying past the first 500 results is now delivered.
