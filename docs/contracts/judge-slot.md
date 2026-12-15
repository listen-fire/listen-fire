# The judge slot's methods

Part of [the adapter protocol](adapter-protocol.md), version 2 (an addition within it; no version of its own).

A judge module settles the identity question an engine's rules cannot settle alone: which of a write's search candidates the asserted record is. listen-fire ships `judge=@builtin/none`, which declines every question (an ambiguous match creates a new record). `judge=@lf/model` (role-modules/judge-model) asks a model instead. It is an installed module, a WebAssembly component that asks the project's models role through listen-fire ([a judge asks the models role](role-modules.md#a-judge-asks-the-models-role)). Run `listen-fire add judge=@lf/model` and write `core: { judge: "@lf/model" }`; it has no settings to connect, and the models role it asks must be filled and connected. Another is a module listen-fire starts, or reaches at its URL, over [the transport](adapter-protocol.md#transport), installed with `slot: judge` and named in `core: { judge: … }`; a module started that way is given the host's models door (`LF_HOST_URL`).

- An installed judge's model calls are made by listen-fire for the run that asked. listen-fire checks the run's cap before each call and adds the cost to the run itself, so the judge reports none. The cap is checked before each call, so a judgment can pass it by the calls already in flight, at most 4, as a program's parallel model calls can.
- A judgment ends by one deadline, 615 seconds from when it starts. Calls still running then are charged to the run when they end, if the run is still open. Otherwise listen-fire writes one line to the error output.
- A judge that listen-fire starts as a process asks the models door itself and reports the cost of its calls in its answer. listen-fire checks no cap before those calls.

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
