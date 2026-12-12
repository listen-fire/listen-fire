---
"@listen-fire/jev": patch
---

listen-fire now runs `jev.score` and `jev.classify` inside itself as a WebAssembly module, so a project that uses `@lf/jev` no longer needs Node to run it. The answers are the same as before.

When Jev is busy, a call is now tried up to four times instead of three, and a server error or an answer lost after the request was sent is sent again too, where before only a rate limit (429) or an overload (529) was. Jev may charge for each try. The cost listen-fire reports for a call is an estimate and counts it once. If Jev says in `Retry-After` how long to wait, the call waits that long; if that would take it past 20 seconds of waiting in all, the call fails at once. Without that header the waits grow from half a second. When the tries are spent the error reads "Jev is overloaded or not answering after 4 tries", followed by the last status Jev sent.

An address the host gives now wins over the `baseUrl` in the credential, which still wins over Jev's own address. A project that sets the address only in the credential works as before.
