---
"@listen-fire/module-kit": patch
---

A served module (`serve-module`, `createModuleProtocolHandler`, `createAdapterProtocolHandler`) keeps the module test kit's call label, the request header `x-listen-fire-kit-call`, for the length of the call, and puts it on every request the call sends: through `ctx.fetch` and through the global `fetch`. The kit uses it to judge a write sent twice by the call that sent it. Only `listen-fire modules test` sends the label. A server that never receives one runs as before: the global `fetch` is wrapped only when the first labelled call arrives.
