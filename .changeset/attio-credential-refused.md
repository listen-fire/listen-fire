---
"@listen-fire/attio": patch
---

A 401 from Attio now fails as "credential refused" and names the `@lf/attio` credential, where before it was a plain "Attio Error: 401" that named nothing. A connection signed in with OAuth is refreshed once by the host and the call is made again, a write included, because Attio refuses a request it does not know the sender of before it does anything. A connection with an access token you entered fails after one try, with the same words, and the write is not sent again.

`listen-fire modules test` now has fixtures for Attio: a small fixed workspace on the fake, and a program for each kind of record the module can make.
