---
"@listen-fire/slack": patch
---

A Slack write that Slack refuses with an error code is now reported as "not applied" (`write_not_applied`), and the engine does not send it again. A message to a channel that does not exist (`channel_not_found`), a reaction on a message that is gone, or blocks Slack refuses (`invalid_blocks`, still with Slack's own words) are examples. Before, these were plain errors (`adapter_error`), which the engine treats as retryable. A write answered with a 408, or with `internal_error`, `fatal_error`, `service_unavailable` or `request_timeout`, or with an answer that is not JSON or has neither `ok` nor an error code, or with a 200 whose body could not be read to the end, is reported as "may have been applied". Slack's own words for these say some of the work may have happened, so the write is not sent again. The rule behind it is unchanged: a read is sent again after a 429, a 5xx other than 501 or a lost connection, and a write only after a 429 or when the connection was never made. A read answered with a 408 is not sent again.

A post, reply or reaction first makes sure the bot is in the channel, which is a write of its own. If joining fails, the write is now reported as "not applied" with "could not join channel C1, so nothing was posted", because the message was never sent. Before, a server error on the join said the message may have been applied.

A bot token Slack refuses (a 401, or `invalid_auth`, `not_authed`, `token_revoked`, `token_expired`, `account_inactive`) now says so and names the `@lf/slack` credential to reconnect. Any call with that token fails at once for the next 30 seconds without being sent, so a run does not ask Slack again for each thing it reads.

A field a run reads from Slack that Slack answers by a second request (a message's `Mentions App`, `User Email` and `Sent By This App`, and `Pressed By Email` on a button press) is now asked through the client that tries again after a server error and waits out a rate limit. Before, a run read it through the delivery's short, never retried lookup, so one server error made the value unknown. A delivery still reads these through the short lookup.

A channel's description offers the workspace's channel names as values of its `Name` field. If listing the channels fails, the failure is now kept for 5 seconds, so the engine asking for the description again does not ask Slack again, and the description comes without the names. Before, each description asked, with all its tries.

The module no longer uses Node except to hand a download to the engine and to give a host a file's bytes as a `Buffer`, so it is ready to be built as a WebAssembly component once file bytes can move without Node. It stays a Node served module for now. The answers kept for a few seconds are now dropped by the clock when they are asked for again, not by a timer.

The types now say a file's bytes are a `Uint8Array` (a `Buffer` is one, and still works). `SlackApiError` has a `writeOutcome` member on a failed write.
