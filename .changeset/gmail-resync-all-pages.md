---
"@listen-fire/gmail": minor
---

When Gmail dropped its change marker, a poll of `Messages` read the first 100 messages since the last look and then moved on, so every message past 100 was never delivered. It now reads every page of that search and delivers all of them. It fails the poll, naming the pages read and the new setting `resync_pages` (default 100 pages: two readings of 5,000 messages), when there are more; the listen's place does not move on a failed poll, so the next poll starts from the same time. A page token Gmail gives twice fails the poll too. Give the setting at connect with `--setting`.

### Breaking

- A program whose listen resynced and relied on the first 100 messages now gets every message Gmail's search shows since the last look, or a failed poll. Raise `resync_pages` for a mailbox that gains more than 5,000 messages between polls.
