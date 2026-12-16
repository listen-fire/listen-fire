---
"@listen-fire/fake-channels": patch
---

The fake Slack's upload address is now made from the host the request came in on, as its other links are, instead of always `localhost:5556`, so an upload reaches a fake on any port. `FAKE_SLACK_TS_BASE`, a whole number of seconds, makes each message the Slack routes create take the next second after it as its `ts`, so two runs of one program on a fresh fake write the same ids. Unset, a `ts` reads as the instant it was made, as before.
