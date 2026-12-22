# models=@lf/openai

The models role answered by OpenAI's Chat Completions API, as a TypeScript module that the module kit builds into a WebAssembly component. It follows listen-fire's TypeScript OpenAI provider (`packages/model-providers/providers/openai.ts`), with the OpenAI SDK replaced by the component's `fetch`, and differs from it where the section "Where it differs" says.

- It exports `lf:module/models@0.1.0` and answers `models.call` and `models.prices` ([the models slot's methods](../../docs/contracts/models-slot.md)).
- One streamed request per turn to `POST /chat/completions`, read whole and reassembled from its events.
- A reply cut off at `maxTokens` is continued where it stopped, up to `maxContinuations` times. Still cut off after that, the answer says `truncated: true` and how many continuations it made.
- A call with a `schema` is asked for as one forced function call. The function's arguments are the answer, as `data` and as text. One request, no continuations; a call severed at the ceiling is a failure, never data.
- An `effort` is sent as OpenAI's `reasoning_effort` (`xhigh` as `high`, which is the top of OpenAI's ladder) for the model names the platform sends one to. For any other name it is left out. When OpenAI answers 400 and the error's `param` field is `reasoning_effort` (the model takes none), the request is made once more without it, and this loaded copy of the module sends none to that model afterwards. The answer says so as `effortSteppedDown: { from: <the effort asked>, to: 'none' }`, on that call and on every later one that asked for an effort.
- A failed request is retried with the attempts and delays of `packages/anthropic/behaviour.json`, the numbers the shared client retries by. Only a timeout, a conflict, a 429, a 5xx, a lost connection or a cut stream is retried; a 400, 401, 403, 404, a refusal by the model or a `content_filter` finish is the call's failure at once. A 429 waits the provider's `Retry-After` (else the file's rate limit wait).
- An endpoint that answers JSON rather than a stream, with no `choices` or an empty list of them, is read as a reply the module cannot use: asked again as a lost connection is, then failed.
- A failure's text holds no run of 6 or more characters of the `api_key` setting. A 401 or 403 answers a text of the module's own, and a `fetch` that throws answers a text by its kind (could not connect, timed out, the connection was cut, the host refused it), with nothing from the vendor's body or the thrown message. Any other failed answer keeps the OpenAI API's own message, with every run of 6 or more characters that also appears in the key taken out. That covers the key whole, a masked copy that keeps its first characters, and a piece of it. A vendor, or whatever answers at an operator's base address override, that sends the key back in another form (encoded in base64, reversed, spelled out, split apart) is not caught, and that text reaches the run's record and the error output. The same removal is applied to a refusal's text and to the cost line's label.
- Each answer carries its usage and its cost, priced from `packages/anthropic/prices.json`, the table the shared client bills from. `models.prices` publishes the prices of the OpenAI models the install sends the names to.
- A reply that carries an answer but no token counts keeps its answer: the call was paid for. Its usage is zero and its cost line is zero. The models contract has no place to say that the vendor did not report usage, so the answer does not say it. A later chunk of a stream whose usage holds no counts leaves the counts an earlier chunk gave as they were.
- OpenAI's prompt count includes tokens read from its cache; the answer's `inputTokens` leaves them out and counts them as `cacheReadTokens`, so no token is priced twice.
- The prompt's blocks are joined into one user message. OpenAI caches a prompt prefix by itself, so the blocks' cache marks are dropped.

## Adding it

Add it, then connect it with an OpenAI API key. Its settings are below.

```
listen-fire add models=@lf/openai
listen-fire connect models=@lf/openai
```

Then name it in `lf.yaml`: `core: { models: "@lf/openai" }`.

## Settings

- `api_key` (secret): the OpenAI API key.
- `model` (optional): the OpenAI model every name goes to. Default `gpt-5-mini`.
- `model_map` (optional): a JSON object from a chat model name to `openai/<model>`, for the names that go to another model than `model`, for example `{"claude-sonnet-5": "openai/gpt-5"}`. A tier name (`sonnet`, `opus`, `opus5`, `haiku`) follows its registry model's line. Every model must have a price in the table, else the call is refused before any request.

The module reaches `api.openai.com`, or the base URL the host lends it. A base URL is the API root as the OpenAI SDK reads it, `/v1` included (`https://api.openai.com/v1` is the default); the module adds `/chat/completions`.

## Where it differs from the provider

- The SDK's own retries are replaced by the attempts and delays of `packages/anthropic/behaviour.json`, and its connection handling by the component's `fetch`, which takes no abort signal: a request that times out is abandoned, not ended.
- A 401 or 403, and a `fetch` that throws, answer a text of the module's own. Every other failure keeps the vendor's message with the key's runs taken out (see above). The SDK's wording of these failures is not copied.
- A model that refuses `reasoning_effort` is asked again without it, and remembered for the life of the loaded module. The provider has no such step.
- A reply with an answer and no token counts keeps its answer and counts zero. A JSON reply with no `choices` is asked again as a transient fault.
- The module refuses a missing `api_key` as `bad_setting`.

## Limits

The manifest declares at most 8 requests at once for each key. The module keeps no count itself; the host is to keep the declared limit around each call.

listen-fire ends a call at 600 seconds, with `the module did not answer within 600s`. The copy then takes no new call and the next call starts in a fresh copy, so anything the module kept in memory between calls is gone. The copy is stopped when its other calls end. One copy may hold 1 GiB of memory.

## What it does not do yet

- A request that has timed out is abandoned, not ended: the component's `fetch` takes no abort signal (`packages/module-kit/component/web.ts`), so the module stops waiting and asks again while the first request may still be running. It does not end it.
- It does not read the provider's rate limit headers.
- It does not send the `OpenAI-Organization` header.
- It has no step down of effort to a lower rung: OpenAI returns no reasoning to tell a call that only thought from one that wrote nothing. `effortSteppedDown` is said only when the effort was dropped altogether.
- It sends no `temperature` or stop sequences: the models contract has none.
- A run's budget is checked by the host before the call, not between the turns of one call.

## Building and testing

```
corepack pnpm --filter @lf/models-openai-module build:component
pnpm --filter @lf/models-openai-module test
```

The build writes `dist/models-openai.wasm`. `listen-fire modules test .`, run in this folder after the build, judges the module on the models role's cases against a fake Chat Completions API (`__test__/serve_fake.ts`, started from the `lf.kit` block of `package.json`; it needs no key or network). The tests run against a fake Chat Completions API on this machine, and against the repository's own fake OpenAI (`apps/cli/src/__test__/fake_vendors.ts`); no test calls OpenAI. `crates/module-component/tests/models_openai.rs` loads the built component with the module runtime's own loader.
