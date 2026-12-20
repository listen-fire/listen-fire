---
"@listen-fire/slack": minor
---

A walk of a channel's `Messages` with no time bound and no `LIMIT` used to return Slack's newest 200 messages and stop. It now reads every page of the channel's history, 200 messages a page, and fails naming the channel, the pages read and the setting `history_pages` when the history is longer than that setting allows (default 25 pages, 5,000 messages). A walk with a `LIMIT` and no `ORDER BY` stops at the page that holds it, also when its `WHERE` tests something Slack cannot (anything but the time): listen-fire reads the history a page at a time, newest first, and stops once it has the messages it asked for. A walk ordered oldest first, as in `channel-[m:Messages ORDER BY m.Timestamp ASC LIMIT 10]->`, has to read the whole history before it can take the first ten, so it reads up to `history_pages` pages and fails past them like a walk with no `LIMIT`. `Replies`, `Members`, `Users` and `Channels` are always read whole, with or without a `LIMIT`. A walk with a time bound that used to end at the page limit with a line in the module's log now fails the same way, where before it returned the pages it had.

### Breaking

- A program that took a channel's newest 200 messages by walking `Messages` with no bound now gets the whole history, or a failure. Add a `LIMIT` in Slack's own order (no `ORDER BY`), or a time bound, or raise `history_pages`.
