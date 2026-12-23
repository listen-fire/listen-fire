---
"@listen-fire/module-kit": patch
"@listen-fire/module-runtime": patch
---
A role module's answer is handed each call's `ctx` as its fourth argument (`SlotAnswer`, `SlotContext`): `ctx.fetch`, whose every request names the call it belongs to, and `ctx.config.baseUrlOverride`, the names an adapter's `ctx` has. `componentRole` reads both from the call's envelope, as `componentAdapter` does. A role module reaches its vendor through `ctx.fetch` and reads the base URL from `ctx.config`, never through the global `fetch` or the `baseUrlOverride` import. A role module must be rebuilt against this kit to load in a Node host; a module built before still runs in listen-fire. `answerSlotRequest` takes the context as an optional fourth argument; a served module is handed its process's own `fetch` by default.
