# The models slot's methods

Part of [the adapter protocol](adapter-protocol.md), version 2 (an addition within it; no version of its own).

A models module answers a host's model calls: the extraction keyword's (`extract` and `extractOne` with a declared node; the `ai(…)` function is removed in 0.17), a plugin's, and a judge's. listen-fire ships none, and fills the role with nothing unless lf.yaml names a module.

## Installing one

Start with an installed module: `listen-fire add models=@lf/anthropic`, then `listen-fire connect models=@lf/anthropic`, and `core: { models: "@lf/anthropic" }` in lf.yaml. `models=@lf/openai` and `models=@lf/gemini` are added the same way ([A module that fills a role](role-modules.md#a-models-module)).

- A module you add and do not connect is refused before any run, and the message gives the command to run. It is refused when a program asks a model (an `extract` or `extractOne`), when the judge declares `models`, or when a program uses a module that declares `models` (an `lf-external.yaml` with `capabilities: [models]`, or a component whose manifest lists it). A project with none of these is not refused.
- A models module is trusted with the key of every project that connects it, and one loaded copy answers every call from that project.
- A call that passes its time limit (600 seconds) is failed with `the module did not answer within 600s`. The module's copy takes no new call, and the next call starts in a fresh copy. The request already sent goes on until the copy's other calls end, so a retry can run beside it for that long.
- A module removes plain copies of its key (any run of 6 or more of its characters) from a vendor's error text. A vendor, or whatever answers at the operator's `base_url_override`, that sends the key back in another form, encoded for example, is not caught, and that text reaches the run's record.
- `base_url_override` lends the module one origin: its scheme, host and port, on any path.
- What the module may reach is decided from the name written in its request, before the name is looked up. A host name the module is lent is connected to even when it resolves to an internal address.

Claude on Vertex and Gemini on Google Cloud are answered by `@listen-fire/models`, an npm package in a repository of its own that runs under Node. A module of your own is one listen-fire starts, or reaches at its URL, over [the transport](adapter-protocol.md#transport). Install it as [a store module](store-slot.md#installing-one) is installed, with `slot: models`, and name it in lf.yaml: `core: { models: acme_llm }`.

## Methods

One request, one answer: no streaming.

| method | params | result |
|---|---|---|
| `models.call` | `{ label, system, userMessage?, blocks?: [{ text, cacheBreakpoint? }], model?, effort?, maxTokens?, maxContinuations?, schema?, toolName?, toolDescription?, runId? }` | `{ text, data?, cost: [{ microdollars, label }], usage: { inputTokens, outputTokens, cacheReadTokens?, cacheCreationTokens? }, truncated?, continuations?, effortSteppedDown?: { from, to } }` |
| `models.prices` (optional) | `{}` | `{ prices: { <model name>: { input, output, cacheRead?, cacheCreation? } } }` |

- **The request** is the models door's (`HostModelRequest`, `packages/engine-contracts/protocol.ts`) and an output ceiling, `maxTokens`; its `effort` may also be `xhigh` (the extraction keyword's `thorough` tier). `runId`, when the call is made inside a run, names that run, so a host's usage rows can attribute the call to it. `model` is a name a movement writes (`sonnet`, `claude-sonnet-5`); the module maps it to its provider's.
- **`schema`** (a JSON schema) asks for the reply as data: `data` is the reply read as that value, `text` its text.
- **`blocks`** is the user message in pieces, which joined are `userMessage`; `cacheBreakpoint: true` marks a place after which a provider that caches prompts may cut its cache. When the prompt has blocks, listen-fire sends both `blocks` and `userMessage`, with the same text, because an older module requires `userMessage`. A module uses `blocks` when present and otherwise `userMessage`, never both. `@listen-fire/models` does no prompt caching: it ignores `cacheBreakpoint`.
- **`maxTokens`** is the output ceiling for one request: the module asks its provider for no more in one turn. listen-fire always sends it: the caller's own, else the ceiling it computes for an extraction (flat, or sized from the prompt with `EXTRACTION_OUTPUT_BUDGET` on). A sent `maxTokens` does not mean "do not continue".
- **`maxContinuations`** is how many times the module may continue a reply the ceiling cut off, each turn with the same `maxTokens`. listen-fire always sends it: five, or one with `EXTRACTION_OUTPUT_BUDGET` on, whatever ceiling the caller named. A module that does not continue answers `truncated: true` when the reply is cut off. A module that gets no `maxContinuations` (an older host) keeps the rule it had before it existed.
- **`truncated: true`** says the reply is still cut off after the module's `maxContinuations` continuations. listen-fire fails the call, naming the label and the ceiling; the tokens spent are still charged. **`continuations`** (the turns added) and **`effortSteppedDown`** (the effort asked, and the lower one the module ran at) are passed on to the caller.
- **`cost`** is what the call spent, priced by the module. A line that is negative, not a number, or more than 1,000,000,000,000 microdollars (one million dollars) fails the call as malformed. The host adds it to the run's spend, so `maxRunCostUsd` counts it. The host refuses a call before it starts once the run's budget is spent.
- **Two kinds of ask reach no run's spend.** The cost rides the module's answer to the step's call, so a call that times out or crashes after the module's ask was billed carries none (the vendor billed 7 microdollars, the module then ran past its time limit: the run's spend stays 0). An ask made outside any step, while the module loads or in a handler for an arriving event, is answered and its cost is charged to no run, with no warning. `maxRunCostUsd` therefore does not count either. `listen-fire` and a Node host both behave so, and did in 0.18.0; a fix follows 0.18.1. The cost a run reports is an estimate of what it spent.
- **A priced call reports a cost.** An answer whose `usage` spent tokens and whose `cost` sums to zero is refused, unless the module publishes that model's price as zero (a free model). A cap that counts a call as free no longer holds.
- **`models.prices`** publishes the module's price of every model name a call may write (`sonnet`, `claude-sonnet-5`), in dollars per million tokens (a missing cache rate bills at the input rate). A module offers it by listing it in its manifest's `methods`. With it, the host refuses before calling a call whose prompt alone, at the model's input price, costs more than the run has left (listen-fire estimates the prompt's tokens as a quarter of its characters); the run pauses as at its cap.
- **`usage`** is the tokens the call spent, required: the host reports it as the run's usage (an extraction's token counts), so every module's calls are counted alike. An answer without it is refused. When the vendor reports no token counts, the installed modules answer usage zero and cost zero, and keep the answer.
- **An error with one of listen-fire's own codes** (`transport`, `unanswered`, `protocol_refused`, `manifest_refused`) is shown as a plain `module_error`, with the module's text: only listen-fire says that it could not reach a module or gave up waiting.
- **A refusal**: `bad_request` for a request missing `system` or `label`, carrying neither `userMessage` nor `blocks`, or naming no model; `module_error` (retryable) for a provider failure.
- Shapes: `packages/engine-contracts/slots/models.ts`.

## Conformance

`modelsSlotCases` and `commonSlotCases('models', …)` (`@listen-fire/module-runtime/module-wire`, re-exported by `movement-engine/public/module-wire`) run against any server: among them, a call that spent tokens reports a cost unless its model is published free, and `models.prices`, when listed, prices `sonnet`. `apps/cli/src/__test__/slot_conformance.test.ts` runs them against `listen-fire --contract-models-slot` (models=@lf/anthropic before a fake Messages API); the `models-gemini` and `models-openai` role modules run them against fake Gemini and OpenAI APIs in the same file.

## Changes

- **2026-10-19** (within adapter protocol 2): the models slot's methods, and modules filling it over the transport.
- **2026-10-19** (within adapter protocol 2): `models.call`'s answer carries `usage`, required; the models door's answer may carry it too.
- **2026-10-20** (within adapter protocol 2): `models.prices`, optional, publishes a module's prices; listen-fire asks it of a module whose manifest lists it, and refuses up front a call whose prompt alone costs more than the run has left. A priced call must report a non-zero cost: listen-fire refuses an answer that spent tokens at no cost unless the model is published free. `models.call`'s `effort` may be `xhigh`.
- **2026-12-14** (within adapter protocol 2): `models.call`'s request may carry `blocks` and `maxContinuations`, and listen-fire always sends `maxTokens`; its answer may carry `truncated`, `continuations` and `effortSteppedDown`. All optional: a module that sends or reads none of them is answered as before. `maxTokens` no longer means "do not continue": a module continues up to `maxContinuations` and says `truncated: true` if still cut off. A module that gets no `maxContinuations` keeps its old rule.
- **Unreleased** (listen-fire 0.18): listen-fire builds no models module in. The role is empty unless lf.yaml names a module, and a program that asks a model is then refused before it runs (`MODELS_ROLE_EMPTY`). `listen-fire --contract-models` is removed: the conformance cases reach an installed module through `--contract-models-slot`.
