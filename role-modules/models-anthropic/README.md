# models=@lf/anthropic

The models role answered by Anthropic's Messages API, as a TypeScript module that the module kit builds into a WebAssembly component. listen-fire runs it when lf.yaml names it (`core: { models: "@lf/anthropic" }`) after `listen-fire add models=@lf/anthropic` and `listen-fire connect models=@lf/anthropic`. It makes its requests through the component's `fetch`.

- It exports `lf:module/models@0.1.0` and answers `models.call` and `models.prices` ([the models slot's methods](../../docs/contracts/models-slot.md)).
- One streamed request per turn, read whole and reassembled from its events.
- A reply cut off at `maxTokens` is continued where it stopped, up to `maxContinuations` times. Still cut off after that, the answer says `truncated: true` and how many continuations it made.
- A reply that spent the whole ceiling thinking is asked again one effort lower, once, and the answer says so (`effortSteppedDown`).
- A failed request is retried with the attempts and delays of `packages/anthropic/behaviour.json`. A 429 waits the provider's `Retry-After` (else the file's rate limit wait).
- A failure's text holds no run of 6 or more characters of the `api_key` setting. A 401 or 403 answers a text of the module's own, and a `fetch` that throws answers a text by its kind (could not connect, timed out, the connection was cut, the host refused it), with nothing from the vendor's body or the thrown message. Any other failed answer keeps the Anthropic API's own message, with every run of 6 or more characters that also appears in the key taken out. That covers the key whole, a masked copy that keeps its first characters, and a piece of it. A vendor, or whatever answers at an operator's base address override, that sends the key back in another form (encoded in base64, reversed, spelled out, split apart) is not caught, and that text reaches the run's record and the error output. The same removal is applied to a refusal's text and to the cost line's label.
- Each answer carries its usage and its cost, priced from `packages/anthropic/prices.json`, which the build reads. `models.prices` publishes that table for every model name a call may write.
- A reply that carries an answer but no token counts keeps its answer: the call was paid for. Its usage is zero and its cost line is zero. The models contract has no place to say that the vendor did not report usage, so the answer does not say it. A later chunk of a stream whose usage holds no counts leaves the counts an earlier chunk gave as they were.
- The prompt's blocks are sent with their cache marks.

## Settings

- `api_key` (secret): the Anthropic API key.

The module reaches `api.anthropic.com`, or the base URL the host lends it.

## How its requests behave

- The request goes through the component's `fetch`, which takes no abort signal: a request that times out is abandoned, not ended.
- A 401 or 403, and a `fetch` that throws, answer a text of the module's own. Every other failure keeps the vendor's message with the key's runs taken out (see above).
- A reply with an answer and no token counts keeps its answer and counts zero.
- The module refuses a missing `api_key` as `bad_setting`.

## Limits

The manifest declares at most 8 requests at once for each key. The module keeps no count itself; the host is to keep the declared limit around each call.

listen-fire ends a call at 600 seconds, with `the module did not answer within 600s`. The copy then takes no new call and the next call starts in a fresh copy, so anything the module kept in memory between calls is gone. The copy is stopped when its other calls end. One copy may hold 1 GiB of memory.

## What it does not do yet

- A request that has timed out is abandoned, not ended: the component's `fetch` takes no abort signal (`packages/module-kit/component/web.ts`), so the module stops waiting and asks again while the first request may still be running. It does not end it.
- It does not read the provider's rate limit headers.
- A run's budget is checked by the host before the call, not between the turns of one call.

## Building and testing

```
corepack pnpm --filter @lf/models-anthropic-module build:component
pnpm --filter @lf/models-anthropic-module test
```

The build writes `dist/models-anthropic.wasm`. `listen-fire modules test .`, run in this folder after the build, judges the module on the models role's cases against a fake Messages API (`__test__/serve_fake.ts`, started from the `lf.kit` block of `package.json`; it needs no key or network). The tests run against a fake Messages API on this machine; no test calls Anthropic. `crates/module-component/tests/models_anthropic.rs` loads the built component with the module runtime's own loader.
