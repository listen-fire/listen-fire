---
"@listen-fire/engine": patch
"@listen-fire/anthropic": patch
---
`parseJson` and `parseJsonReply`, which read a model's reply as JSON, are exported from `@listen-fire/engine/public/models`. `@listen-fire/anthropic` re-exports them from there and no longer depends on `jsonrepair`; `@listen-fire/engine` does.
