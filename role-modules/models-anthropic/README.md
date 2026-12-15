# models=@lf/anthropic

The models role answered by Anthropic's Messages API, as a TypeScript module that the module kit builds into a WebAssembly component. It follows listen-fire's built in Anthropic client (`crates/lf/src/anthropic.rs`) over the component's `fetch`, and differs from it where the section "Where it differs" says.

- It exports `lf:module/models@0.1.0` and answers `models.call` and `models.prices` ([the models slot's methods](../../docs/contracts/models-slot.md)).
- One streamed request per turn, read whole and reassembled from its events.
- A reply cut off at `maxTokens` is continued where it stopped, up to `maxContinuations` times. Still cut off after that, the answer says `truncated: true` and how many continuations it made.
- A reply that spent the whole ceiling thinking is asked again one effort lower, once, and the answer says so (`effortSteppedDown`).
- A failed request is retried with the attempts and delays of `modules/anthropic/behaviour.json`. A 429 waits the provider's `Retry-After` (else the file's rate limit wait).
- A failure's text holds no run of 6 or more characters of the `api_key` setting. A 401 or 403 answers a text of the module's own, and a `fetch` that throws answers a text by its kind (could not connect, timed out, the connection was cut, the host refused it), with nothing from the vendor's body or the thrown message. Any other failed answer keeps the Anthropic API's own message, with every run of 6 or more characters that also appears in the key taken out. That covers the key whole, a masked copy that keeps its first characters, and a piece of it. A key rewritten some other way (reversed, spelled out, split apart) is not caught. The same removal is applied to a refusal's text and to the cost line's label.
- Each answer carries its usage and its cost, priced from `modules/anthropic/prices.json`, the table the built in client bills from. `models.prices` publishes that table for every model name a call may write.
- A reply that carries an answer but no token counts keeps its answer: the call was paid for. Its usage is zero and its cost line is zero. The models contract has no place to say that the vendor did not report usage, so the answer does not say it. A later chunk of a stream whose usage holds no counts leaves the counts an earlier chunk gave as they were.
- The prompt's blocks are sent with their cache marks.

## Settings

- `api_key` (secret): the Anthropic API key.

The module reaches `api.anthropic.com`, or the base URL the host lends it.

## Where it differs from the built in client

- The request goes through the component's `fetch`, not the client's own HTTP stack, and `fetch` takes no abort signal: a request that times out is abandoned, not ended.
- A 401 or 403, and a `fetch` that throws, answer a text of the module's own. Every other failure keeps the vendor's message with the key's runs taken out (see above). The built in client's wording of these failures is not copied.
- A reply with an answer and no token counts keeps its answer and counts zero.
- The module refuses a missing `api_key` as `bad_setting`.

## Limits

The manifest declares at most 8 requests at once for each key. The module keeps no count itself; the host is to keep the declared limit around each call.

## What it does not do yet

- A request that has timed out is abandoned, not ended: the component's `fetch` takes no abort signal (`packages/module-kit/component/web.ts`), so the module stops waiting and asks again while the first request may still be running. It does not end it.
- It is not the models role's default: the built in client still is.
- listen-fire does not yet run it for the models role. That path is later work.
- It does not read the provider's rate limit headers.
- A run's budget is checked by the host before the call, not between the turns of one call.

## Building and testing

```
node role-modules/models-anthropic/build.mjs
pnpm --filter @lf/models-anthropic-module test
```

The build writes `models-anthropic.wasm` beside this file. The tests run against a fake Messages API on this machine; no test calls Anthropic. `crates/module-component/tests/models_anthropic.rs` loads the built component with the module runtime's own loader.
