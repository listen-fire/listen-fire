---
"@listen-fire/engine": patch
---
A call to a module served over the wire (`createRemoteAdapter`) has a deadline, `callDeadlineMs` on its config: 600000 by default, as listen-fire's `callTimeout`, a whole number from 1 to 2147483647, else refused when the adapter is made. A call past it fails with `Remote adapter at <url> did not answer "<method>" within <s>s (callDeadlineMs allows longer)`. fetch's own limits on a call's headers and body are off, so a call that waits longer than 300 seconds is answered when its deadline allows it. The engine depends on `undici` 7.30.2 for that.
