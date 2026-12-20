---
"@listen-fire/slack": minor
---

A walk of a channel's `Messages` with no time bound and no `LIMIT` used to return Slack's newest 200 messages and stop. It now reads every page of the channel's history, 200 messages a page, and fails naming the channel, the pages read and the setting `history_pages` when the history is longer than that setting allows (default 25 pages, 5,000 messages). A walk with a `LIMIT` stops at the page that holds it, also when its `WHERE` tests something Slack cannot (anything but the time): listen-fire reads the history a page at a time and stops once it has the messages it asked for. A walk with a time bound that used to end at the page limit with a line in the module's log now fails the same way, where before it returned the pages it had.

### Breaking

- A program that took a channel's newest 200 messages by walking `Messages` with no bound now gets the whole history, or a failure. Add a `LIMIT`, or a time bound, or raise `history_pages`.
