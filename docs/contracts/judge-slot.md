# The judge slot's methods

Part of [the adapter protocol](adapter-protocol.md), version 2 (an addition within it; no version of its own).

A judge module settles the identity question an engine's rules cannot settle alone: which of a write's search candidates the asserted record is. listen-fire ships `judge=@builtin/none`, which declines every question (an ambiguous match creates a new record). `@listen-fire/judge-llm` (modules/judge-llm) is the model-backed judge served as a module: it asks its model call of the host's models door (`LF_HOST_URL`, which listen-fire hands the slots' modules it starts), so it runs on whatever fills the host's models slot. `judge=@lf/model` (role-modules/judge-model) is the same judge as an installed module, a WebAssembly component that asks the project's models role through listen-fire ([a judge asks the models role](role-modules.md#a-judge-asks-the-models-role)); a project runs it only when it names it, `core: { judge: "@lf/model" }`. Another is a module listen-fire starts, or reaches at its URL, over [the transport](adapter-protocol.md#transport), installed with `slot: judge` and named in `core: { judge: … }`.

## Methods

| method | params | result |
|---|---|---|
| `judge.arbitrate` | `{ asserted, candidates, recordType, constraints, languageVersion }` | `{ index, judgeUnavailable?, cost }` |

- **`candidates`** are the search's answers as the adapter gave them; **`constraints`** the write's uniqueness (`{ any: [{ all: [{ field, fuzzy? }] }] }`); **`languageVersion`** the asking run's (whether a blank key is a key).
- **`index`** names the candidate the record is, by its place in `candidates` from 0, or `null` to create a new one. Any other answer (past the end, negative, fractional, not a number) is a judge that could not say: the write creates, and notes why as for `judgeUnavailable`.
- **`judgeUnavailable`** says why the judge could not be asked (its own call failed), with `index: null`, so the write reads as not asked rather than as a considered decline. A host that cannot reach the module answers the same way.
- **`cost`** as [the models slot's](models-slot.md#methods).
- **A refusal**: `bad_request` when `candidates` is not a list.
- Shapes: `packages/engine-contracts/slots/judge.ts`.

## Conformance

`judgeSlotCases` and `commonSlotCases('judge', …)` (`@listen-fire/module-runtime/module-wire`, re-exported by `movement-engine/public/module-wire`); `apps/cli` runs them against `listen-fire --contract-judge`, and against `judge=@lf/model` through `listen-fire --contract-judge-slot`.

## Changes

- **2026-10-19** (within adapter protocol 2): the judge slot's methods, and modules filling it over the transport.
- **2026-10-20** (within adapter protocol 2): listen-fire hands the models door (`LF_HOST_URL`, `LF_HOST_TOKEN`) to the slots' modules it starts, as to the externals, so a judge module can ask it for model calls.
- **Unreleased** (listen-fire 0.18): `judge=@lf/model`, an installed judge, and `--contract-judge-slot`.
