---
"@listen-fire/slack": minor
---

A channel's `Members`, the workspace's `Users` and the roster an `@[Name]` mention is matched against used to be Slack's first page only, so a channel of more than 1000 members, or a workspace of more than 1000 users, came back short and nobody was told. They now read every page. A read longer than a setting allows fails naming what it was reading and the setting: `member_pages` (pages of 1000 members, default 100) and `user_pages` (pages of 1000 users, default 50), given at connect with `--setting`. A cursor Slack gives twice fails the read too.

### Breaking

- A program that relied on `Members` or `Users` being short now gets all of them, or a failure.
- A message with an `@[Name]` mention now fails the write, with nothing posted, when the channel's members or the workspace's users cannot be read: Slack refuses the list, its rate limit outlasts the retries, or the list is longer than `user_pages` or `member_pages` allows. The failure names the mention and why. Before, the message was posted with the bare name, and the person was not notified.
