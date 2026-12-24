# @listen-fire/anthropic

## 0.13.1

### Patch Changes

- 8d2ab0b: `parseJson` and `parseJsonReply`, which read a model's reply as JSON, are exported from `@listen-fire/engine/public/models`. `@listen-fire/anthropic` re-exports them from there and no longer depends on `jsonrepair`; `@listen-fire/engine` does.
- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.13.0

### Minor Changes

- 159338b: The host's plain model entry is removed. `ai(…)` was its only caller, and 0.17 refuses `ai(…)`, so nothing could reach it. A host deletes `llm.client` from `EngineHost['llm']`, and `pricedModels({ client, extractCall })` is `pricedModels({ extractCall })`; `HOST_FAMILIES` no longer lists `llm.client`, and `ModelClient`, `LlmClient`, `LlmCallInput` and `HostLlmClient` are gone. `@listen-fire/anthropic` drops `makeAnthropicLlmClient` and keeps `makeAnthropicExtractCallClient`. A host that still passes `client` gets a TypeScript error. The committed wasm artifact carries the engine side.

### Patch Changes

- ab76c34: Needs Node 24.20 or later: `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`). The toolchain and its tests run on Node 24 only (the core's CHANGELOG, under its next patch).
- 72e3623: The package asks for zod 4.6.7, the version this repository already ran, where it asked for 4.1.12. An installed package no longer pulls in the older zod, and the types it ships (built against 4.6.7) type-check against the zod it installs.

## 0.12.7

### Patch Changes

- The command is now `listen-fire`, no longer `lf`: every message, hint, description and handbook page that tells someone what to run names `listen-fire` (for example `listen-fire connect s3_files`, `listen-fire credential add --module webhook <name>`). Module names (`@lf/…`), `lf.yaml`, `.lf/` and `LF_*` variables are unchanged.

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
