# models=@lf/gemini

The models role answered by Google's Gemini API with an API key, as a TypeScript module that the module kit builds into a WebAssembly component. It follows listen-fire's TypeScript Gemini provider (`packages/model-providers/providers/gemini.ts`), with the Google SDK replaced by the component's `fetch`, and differs from it where the section "Where it differs" says.

- It exports `lf:module/models@0.1.0` and answers `models.call` and `models.prices` ([the models slot's methods](../../docs/contracts/models-slot.md)).
- One streamed request per turn to `POST /v1beta/models/<model>:streamGenerateContent?alt=sse`, read whole and reassembled from its events. The key goes in the `x-goog-api-key` header, so no address holds it.
- A reply cut off at `maxTokens` is continued where it stopped, up to `maxContinuations` times. Still cut off after that, the answer says `truncated: true` and how many continuations it made.
- A call with a `schema` is asked for as one forced function call. The function's arguments are the answer, as `data` and as text. One request, no continuations; a reply severed at the ceiling is a failure, never data. A schema whose definitions refer back to themselves is refused before any request, because Gemini would ignore it rather than refuse it.
- An `effort` is sent as Gemini's thinking level (`low`, `medium`, `high`; `xhigh` as `high`, the top level) with thought summaries asked for, for the model names the platform sends one to. The summaries are not part of the text. A call that spends its whole ceiling thinking and writes nothing is asked again once, one effort lower, and the answer says so in `effortSteppedDown`. For any other call a Flash model is told to think with a budget of 0, and a Pro model is left at its own default (it cannot be told not to think).
- A failed request is retried with the attempts and delays of `packages/anthropic/behaviour.json`, the numbers the shared client retries by. Only a timeout, a conflict, a 429, a 5xx, a lost connection or a cut stream is retried; a 400, 401, 403, 404, a refused prompt or a finish the call cannot use (`SAFETY`, `RECITATION` and the like) is the call's failure at once. A 429 waits the provider's `Retry-After` (else the file's rate limit wait).
- A failure's text holds no run of 6 or more characters of the `api_key` setting. A 401 or 403 answers a text of the module's own, and a `fetch` that throws answers a text by its kind (could not connect, timed out, the connection was cut, the host refused it), with nothing from the vendor's body or the thrown message. Any other failed answer keeps the Gemini API's own message, with every run of 6 or more characters that also appears in the key taken out. That covers the key whole, a masked copy that keeps its first characters, and a piece of it. A vendor, or whatever answers at an operator's base address override, that sends the key back in another form (encoded in base64, reversed, spelled out, split apart) is not caught, and that text reaches the run's record and the error output. The same removal is applied to a refusal's text and to the cost line's label.
- Each answer carries its usage and its cost, priced from `packages/anthropic/prices.json`, the table the shared client bills from. `models.prices` publishes the prices of the Gemini models the install sends the names to.
- A reply that carries an answer but no token counts keeps its answer: the call was paid for. Its usage is zero and its cost line is zero. The models contract has no place to say that the vendor did not report usage, so the answer does not say it. A later chunk of a stream whose usage holds no counts leaves the counts an earlier chunk gave as they were.
- Gemini's prompt count includes tokens read from its cache; the answer's `inputTokens` leaves them out and counts them as `cacheReadTokens`, so no token is priced twice. Thought tokens are billed as output.
- The prompt's blocks are joined into one user message. Gemini caches a prompt prefix by itself and has no cache mark, so the blocks' cache marks are dropped.

## Adding it

Add it, then connect it with a Gemini API key. Its settings are below.

```
listen-fire add models=@lf/gemini
listen-fire connect models=@lf/gemini
```

Then name it in `lf.yaml`: `core: { models: "@lf/gemini" }`.

## Settings

- `api_key` (secret): the Gemini API key. Without it every call is refused: the Google Cloud mode (a service account) comes in a later release, and an API key is needed today.
- `model` (optional): the Gemini model every name goes to. Default `gemini-3.8-flash`.
- `model_map` (optional): a JSON object from a chat model name to `gemini/<model>`, for the names that go to another model than `model`, for example `{"claude-sonnet-5": "gemini/gemini-3.1-pro-preview"}`. A tier name (`sonnet`, `opus`, `opus5`, `haiku`) follows its registry model's line. Every model must have a price in the table, else the call is refused before any request.

The module reaches `generativelanguage.googleapis.com`, or the base URL the host lends it. A base URL is the API root without the version (`https://generativelanguage.googleapis.com` is the default); the module adds `/v1beta/models/...`. The module writes no log lines.

## Where it differs from the provider

- The SDK's own retries are replaced by the attempts and delays of `packages/anthropic/behaviour.json`, and its connection handling by the component's `fetch`, which takes no abort signal: a request that times out is abandoned, not ended.
- A 401 or 403 (as a status or as an error event in the stream), and a `fetch` that throws, answer a text of the module's own. Every other failure keeps the vendor's message with the key's runs taken out (see above). The SDK's wording of these failures is not copied.
- A reply with an answer and no token counts keeps its answer and counts zero, and a later chunk of a stream whose usage holds no counts leaves the counts an earlier chunk gave as they were.
- The module refuses a missing `api_key` as `bad_setting`, and does not refuse a priced model that is not a chat model.
- It has no Google Cloud mode.

## Limits

The manifest declares at most 8 requests at once for each key. The module keeps no count itself; the host is to keep the declared limit around each call.

listen-fire ends a call at 600 seconds, with `the module did not answer within 600s`. The copy then takes no new call and the next call starts in a fresh copy, so anything the module kept in memory between calls is gone. The copy is stopped when its other calls end. One copy may hold 1 GiB of memory.

## What it does not do yet

- It does not refuse a priced model that is not a chat model (`gemini-embedding-001` is in the price table): neither the price table nor anything else the module reads says which priced models are chat models. A `model` or `model_map` line that names one is accepted and fails at the vendor.
- A request that has timed out is abandoned, not ended: the component's `fetch` takes no abort signal (`packages/module-kit/component/web.ts`), so the module stops waiting and asks again while the first request may still be running. It does not end it.
- It has no Google Cloud mode (a service account, a project and a region).
- It does not read the provider's rate limit headers, and does not honour `retry-after-ms`.
- It sends no `temperature` or stop sequences: the models contract has none.
- It sends a schema as the request gave it. The shared client adds `$schema` and an empty `additionalProperties` to it first; this module does not add them.
- A reply that holds a function call counts as a tool use whatever it finished on, as the provider takes it.
- A run's budget is checked by the host before the call, not between the turns of one call.

## Building and testing

```
corepack pnpm --filter @lf/models-gemini-module build:component
pnpm --filter @lf/models-gemini-module test
```

The build writes `dist/models-gemini.wasm`. `listen-fire modules test .`, run in this folder after the build, judges the module on the models role's cases against a fake Gemini API (`__test__/serve_fake.ts`, started from the `lf.kit` block of `package.json`; it needs no key or network). The tests run against a fake Gemini API on this machine, against the repository's own fake Gemini (`apps/cli/src/__test__/fake_vendors.ts`), and against the provider itself running through the Google SDK, to hold the requests and the replies equal; no test calls Google. `crates/module-component/tests/models_gemini.rs` loads the built component with the module runtime's own loader.
