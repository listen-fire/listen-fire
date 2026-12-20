---
"@listen-fire/slack": minor
---

A thread's `Replies` (25 pages of 200) and the workspace's channel list (50 pages of 1000) used to stop at their page limit with a line in the module's log, and return the pages they had: a long thread came back short, and a channel past the limit read as "not found". They now fail naming what was being read, the pages read and the setting that raises the limit: `replies_pages` (default 25) and `channel_pages` (default 50), given at connect with `--setting`. A cursor Slack gives twice fails the read too.

### Breaking

- A program that read a thread of more than 5,000 replies, or a workspace of more than 50,000 channels, and took what came back, now gets a failure. Raise the setting.
