# @lf/slack

Slack as a module: post messages, read the workspace (channels, members, history, threads), and listen to a channel's `Messages`, a message's `Reactions` and its `Interactions`. The handbook section (`handbook_section.ts`) is what an author reads; this file is for whoever runs the host.

## Install and connect

```
listen-fire add @lf/slack
listen-fire connect @lf/slack
listen-fire credential add --module slack team_slack
```

The credential asks for:

- `accessToken`: the bot token (`xoxb-…`).
- `teamId` (optional): the workspace id.
- `enterpriseId` (optional): the enterprise id.
- `baseUrl` (optional): the address of the Slack Web API. Empty means Slack's own.

The module reaches `slack.com` and `files.slack.com`.

## A first program

```
chat = connect `@lf/slack` using team_slack
general = only(chat-[c:Channels WHERE c.Name == "general"]->)
```

The walk finds the channel named `general`. A write along its `Messages` edge posts there.

## Settings

Each Slack delivery (a message, a reaction, a press) may need two lookups the delivery does not carry: the channel's name (`conversations.info`, kept a minute) and the app's bot user (`auth.test`, kept an hour), which `Mentions App` compares. Slack wants an answer to a delivery within three seconds, so these lookups are bounded. A lookup that fails is not retried and does not hold the delivery: the arrival goes on without what it could not read, and a listen that needed it cannot be judged.

Set them when connecting the module: `listen-fire connect @lf/slack --setting lookup_timeout_ms=3000`, one `--setting <name>=<value>` for each. They are read on every call, so a changed setting applies to the next call. The module reads no environment variable. A value that is not a whole number in range fails the delivery's lookups by the setting's name; it is not replaced by the default.

| setting | default | what it bounds |
|---|---|---|
| `lookup_timeout_ms` | 2000 | how long one lookup may take (at least 1) |
| `lookup_retries` | 0 | how many times a failed lookup is asked again, waiting 1 second, then 2, then 4; a rate-limited one never is |
| `lookup_failure_cache_ms` | 5000 | how long a failed lookup answers its failure before Slack is asked again, so an outage is not asked once per delivery (0: not kept) |
| `member_pages` | 100 | the most pages of 1000 members one read of a channel's `Members` takes (at least 1) |
| `user_pages` | 50 | the most pages of 1000 users one read of `Users`, or of the roster behind `Members` and an `@[Name]` mention, takes (at least 1) |
| `history_pages` | 25 | the most pages of 200 messages one read of a channel's `Messages` takes (at least 1) |
| `replies_pages` | 25 | the most pages of 200 replies one read of a thread's `Replies` takes (at least 1) |
| `channel_pages` | 50 | the most pages of 1000 channels one read of `Channels`, or a lookup of a channel by name, takes (at least 1) |
| `rate_limit_wait_seconds` | 120 | the longest one rate limit wait of a run's call, in seconds (1 to 3600); a longer one fails the call naming this setting |
| `rate_limit_waits` | 3 | how many rate limit waits one call of a run sits through (0 to 20); the next one fails the call naming this setting |
| `refused_token_seconds` | 30 | how long a token Slack refused is not sent again, so the next calls fail at once naming the refusal, in seconds (0 to 3600) |
| `cache_seconds` | 60 | how long a read of the users, of a channel or of its members is kept, in seconds (0 to 600); a user's profile is kept 5 times as long, the app's own identity 60 times |

Deliveries arriving together that need the same lookup ask Slack once.

A read that comes in pages returns every page, or fails naming what it was reading, how many pages it took and the setting that raises the limit. It never returns the pages it had. A channel with 10,000 members takes 10 requests for `Members` and 10 more for the users behind them. Reading 10,000 messages of a channel's history takes 50 requests, which is past `history_pages` at its default (5,000 messages): a `LIMIT` with no `ORDER BY` stops the read at the page that holds the messages it asks for, newest first, whatever else the `WHERE` tests, while `ORDER BY m.Timestamp ASC LIMIT 10` reads the whole history up to `history_pages` and fails past it. A `LIMIT` does not shorten a read of `Replies`, `Members`, `Users` or `Channels`. Reading the 10,000 replies of one thread takes 50 requests, and listing 10,000 channels takes 10. A message with an `@[Name]` mention reads the same two lists to tag the person. If either cannot be read, because Slack refuses it or it is longer than its setting allows, the write fails naming the mention, and nothing is posted.

## Files

The module is built as a WebAssembly component and declares `files`, so listen-fire lends each call a way to move a file's bytes as a stream.

- **Read a file.** A message's `Files` hold what it shares. A program reads one's text with `File.read(attachment.File)`, or passes the file on to another system. The module asks `files.info` for the file by its id, then fetches the private link it names. listen-fire stores the answer as it arrives, in pieces, and the module never holds the whole file.
- **The bot token.** The module sends the token to the Web API and to the private link, and to a link only when it is `https` on `files.slack.com`, or on the origin of the API base URL it was given. A link on any other host, with another port, or with a name and password in it, is refused by name before any request is made. A redirect from the link, or from a Web API request, is not followed. On the file paths (a download and an upload), the token and the links are left out of every error, log line and answer the module makes; the host stays in them.
- **What the link answers.** The module gives listen-fire the size and type `files.info` states. A link that answers an HTML page where the file's own type is not HTML (what Slack sends when the token cannot read the file) fails by name, and nothing is stored. A download that ends at another length fails by name too.
- **Send a file.** A message with a `File` asks Slack for an upload address with the file's length (`files.getUploadURLExternal`), posts the bytes to it with that length declared and no `Authorization` header, then completes the upload to the channel (`files.completeUploadExternal`). The address is used only on the same two origins as the private link. A file value with no length (one made from a web address) is refused as not applied before anything is sent. The file is read from listen-fire's store again for each attempt.
- **Failures of an upload.** Nothing is in the channel until the upload is completed. A failure to get the address, to use it, or to post the bytes is reported as not applied, and the post of the bytes is asked again after a server error or a lost answer, as a read is. The module declares that post to listen-fire as a request that may be repeated, because Slack shows nothing in a channel until the last of the three calls, and each attempt of a write asks for a new address. A failure of the completion follows the write rule below.
- **Served by Node.** A Slack module served as a Node process cannot read or send a file's bytes in this release; built as a component it can.

## Rate limits and retries

Every call goes through the host's fetch. Calls a run makes (everything except a delivery's lookups):

- A rate limit (429) waits the `Retry-After` Slack states when it is at most 120 seconds, and asks again. Slack answers near 60 seconds on the methods that read a channel's history and a thread's replies.
- A call waits at most 3 times. A longer `Retry-After`, or a fourth rate limit, fails the call at once, and the error names the method and the wait.
- A read that failed with a server error or a lost connection is tried up to 4 times in all, waiting at most 20 seconds in all. A status such as 403 fails at once.
- A write is sent again only after a rate limit or when the connection was never made. A write that failed any other way says it may have been applied.
- A write Slack refuses with an error code says it was not applied. A write answered with a 408, or with `internal_error`, `fatal_error`, `service_unavailable` or `request_timeout`, or with an answer that is not JSON, says it may have been applied.
- A bot token Slack refuses (a 401, or `invalid_auth`, `not_authed`, `token_revoked`, `token_expired`, `account_inactive`) is not sent again by any call for 30 seconds, and the error names the `@lf/slack` credential.
- The channel names a channel type's description offers are asked in one sequence of attempts; if that fails, the failure is kept for 5 seconds and the description comes without the names.
- One call's worst case is 3 waits of 120 seconds plus those 20 seconds, under the 600 seconds a host gives one module call by default (`callTimeout` in `lf.yaml`). A call that reads many pages of history can still pass that limit.

A delivery's lookups never wait on a rate limit: they fail at once.

## Testing the module

`listen-fire modules test .`, run in this folder, runs the programs in `kit-writes/` against a fake Slack.
