---
"@listen-fire/gmail": minor
---

The Gmail module no longer uses `googleapis`, Node's `Buffer` or `node:crypto`, and it depends on no other module. Each of its nine calls is a plain request to Gmail's REST paths through the host's fetch. Messages and attachments are bytes (`Uint8Array`), encoded by the module's own base64. A program does not change: the message Gmail is handed is the same text, byte for byte. Every id and page token in a request is encoded. Gmail keeps its own copy of Google's sign in constants, where it read them from another module's package.

- A base URL override (the dev loop's fake) is now used whole, path included. It used to keep only its origin.
- A message past 25 MiB (Gmail's own limit for one message) is refused by name before anything is sent, for a send and for a draft. The whole message still goes as one `raw` field.

Retries now follow module-kit's `retryingFetch`. What changed, against `googleapis`:

- A read is tried 4 times in all, as before. The waits were 0.1, 0.5 and 1.5 seconds. They are now at most 0.5, 1 and 2 seconds, and all the waiting on one request adds up to at most 20 seconds.
- A 429 or a 503 now waits the `Retry-After` Google states. It used to wait 0.1 seconds. A wait that does not fit in what is left of the 20 seconds fails the call at once.
- A 408 and a 501 are no longer tried again.
- A read whose connection was lost is tried 4 times in all, where it was 3.
- When the tries are spent, the error says the status, the tries and the wait, and what Google answered up to 300 characters, where it said Google's error message alone: `Gmail users.getProfile failed (other 503): HTTP 503 after 4 attempts (waited 3.5s): …`.
- A send or a draft was never tried again. It is now tried again after a 429, or when the connection was never made.
- A send or a draft answered with a server error, or whose connection was lost after it was sent, now fails with the error that says it may have been applied (`write_may_have_applied`), where it failed as a plain Gmail error. A send or a draft that Google refused with a 429 on every try fails saying it was not applied.
- A failed answer's body is waited for at most 2 seconds.
