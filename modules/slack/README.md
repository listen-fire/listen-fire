# @lf/slack

Slack as a module: post messages, read the workspace (channels, members, history, threads), and listen to a channel's `Messages`, a message's `Reactions` and its `Interactions`. The handbook section (`handbook_section.ts`) is what an author reads; this file is for whoever runs the host.

## Settings

Each Slack delivery (a message, a reaction, a press) may need two lookups the delivery does not carry: the channel's name (`conversations.info`, kept a minute) and the app's bot user (`auth.test`, kept an hour), which `Mentions App` compares. Slack wants an answer to a delivery within three seconds, so these lookups are bounded. A lookup that fails is not retried and does not hold the delivery: the arrival goes on without what it could not read, and a listen that needed it cannot be judged.

Set them when connecting the module: `listen-fire connect @lf/slack --setting lookup_timeout_ms=3000`, one `--setting <name>=<value>` for each. They are read on every call, so a changed setting applies to the next call. The module reads no environment variable. A value that is not a whole number in range is the default.

| setting | default | what it bounds |
|---|---|---|
| `lookup_timeout_ms` | 2000 | how long one lookup may take (at least 1) |
| `lookup_retries` | 0 | how many times a failed lookup is asked again, waiting 1 second, then 2, then 4; a rate-limited one never is |
| `lookup_failure_cache_ms` | 5000 | how long a failed lookup answers its failure before Slack is asked again, so an outage is not asked once per delivery (0: not kept) |

Deliveries arriving together that need the same lookup ask Slack once.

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
