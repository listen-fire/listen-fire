---
"@listen-fire/engine": minor
"@listen-fire/engine-contracts": minor
"@listen-fire/anthropic": minor
---

The host's plain model entry is removed. `ai(…)` was its only caller, and 0.17 refuses `ai(…)`, so nothing could reach it. A host deletes `llm.client` from `EngineHost['llm']`, and `pricedModels({ client, extractCall })` is `pricedModels({ extractCall })`; `HOST_FAMILIES` no longer lists `llm.client`, and `ModelClient`, `LlmClient`, `LlmCallInput` and `HostLlmClient` are gone. `@listen-fire/anthropic` drops `makeAnthropicLlmClient` and keeps `makeAnthropicExtractCallClient`. A host that still passes `client` gets a TypeScript error. The committed wasm artifact carries the engine side.
