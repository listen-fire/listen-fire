# ocr=@lf/gemini

The ocr role (text from scans) answered by Google's Gemini API with an API key, as a TypeScript module that the module kit builds into a WebAssembly component. It ports the OCR of the old Node form, `@listen-fire/models`, with the Google SDK replaced by the component's `fetch`.

- It exports `lf:module/ocr@0.1.0` and answers `ocr.read` and `ocr.prices` ([the ocr slot's methods](../../docs/contracts/ocr-slot.md)).
- A read is one request to `POST /v1beta/models/<model>:generateContent`. The file goes inline (base64) beside an instruction to transcribe it; the reply is read whole. The key goes in the `x-goog-api-key` header, so no address holds it.
- It reads a PDF (`application/pdf`) and an image (`image/png`, `image/jpeg`, `image/webp`, `image/heic`, `image/heif`). Any other type is refused as `unsupported_type` before a request.
- The text is the model's transcription, page by page, each page beginning with a line holding only `>>PAGE_START<<` (the mark Document AI's reader writes too). A table is written row by row, its cells separated by ` | `.
- `pages` is one for an image. For a PDF it is the count of `/Type /Page` in the file's bytes, at least one. A PDF that keeps its page objects inside compressed object streams is counted as one page; the model still reads every page, and the cost is by tokens either way.
- The cost line is `gemini/<model>`, priced from `packages/anthropic/prices.json` (the table the shared client bills from) by the token counts the reply carries. Prompt tokens read from the vendor's cache are counted once, at the cache price; thought tokens are billed as output. A reply with text and no token counts keeps its text and costs zero.
- A reply that stopped at the output ceiling is refused, not returned: a transcription cut short is not the file's text. A reply that stopped on any other finish than `STOP` (`SAFETY`, `RECITATION` and the like), or a file the API refuses, is the read's failure at once.
- A failed request is retried with the attempts and delays of `packages/anthropic/behaviour.json`. Only a timeout, a conflict, a 429, a 5xx, a lost connection or an answer that is not JSON is retried. A 429 waits the provider's `Retry-After` (else the file's rate limit wait).
- A failure's text holds no run of 6 or more characters of the `api_key` setting. A 401 or 403 answers a text of the module's own; a `fetch` that throws answers a text by its kind (could not connect, timed out, the connection was cut, the host refused it). Any other failed answer keeps the Gemini API's own message with the key's runs taken out. A vendor, or whatever answers at an operator's base address override, that sends the key back in another form (encoded, reversed, split apart) is not caught.

## Adding it

Add it, then connect it with a Gemini API key. Its settings are below.

```
listen-fire add ocr=@lf/gemini
listen-fire connect ocr=@lf/gemini
```

Then name it in `lf.yaml`: `core: { ocr: "@lf/gemini" }`.

## Settings

Every number the module fixes has a default and an override on the connection. An override that is not a positive whole number refuses the call by the setting's name; it is never replaced by the default. An empty one is the default.

- `api_key` (secret): the Gemini API key. Without it every read is refused with `a file read needs the api_key setting, a Gemini API key`.
- `model` (optional): the Gemini model that reads a file. Default `gemini-3.8-flash`.
- `model_map` (optional): a JSON object from a chat model name to `gemini/<model>`. The line for `claude-sonnet-5` (the model a call named `sonnet` goes to) picks the reader, over `model`. Lines for other names are checked and ignored. The model must have a price in the table, else the call is refused before any request.
- `max_output_tokens` (optional): the most tokens of text one read may write. Default 32000.
- `max_file_bytes` (optional): the most bytes of one file sent to the API. Default 15000000, so that its base64 and the instruction stay inside the 20 MB the API takes in one request. A larger file is refused as `file_too_large` before a request. The host's own cap (`LF_ROLE_FILE_MAX_BYTES`, 16 MiB) applies first.
- `request_timeout_ms` (optional): how long one request may take before it is abandoned. Default 600000.
- `tokens_per_page` (optional): the input tokens one page is priced at by `ocr.prices`. Default 258, the tokens Gemini bills a PDF page or an image up to a tile as. A read's cost is by the tokens the reply reports, never by this number.

The module reaches `generativelanguage.googleapis.com`, or the base URL the host lends it (`base_url_override` on the connection). A base URL is the API root without the version (`https://generativelanguage.googleapis.com` is the default); the module adds `/v1beta/models/...`. The module writes no log lines.

## Limits

The manifest declares at most 8 requests at once for each key. Neither the module nor listen-fire keeps that limit: listen-fire keeps a module's declared limits for an adapter, not for a role module. listen-fire runs at most 8 calls at once on one copy of a scans module (`LF_ROLE_OCR_CALLS_IN_FLIGHT`); a call past that waits its turn within its 600 seconds, and fails saying it waited for its turn if the time runs out first, at that moment even while every place is held. At most 32 calls may wait (`LF_ROLE_OCR_CALLS_WAITING`); one that arrives past that is refused at once saying the module is busy. One copy serves every tenant.

listen-fire ends an ocr call at 600 seconds (`LF_ROLE_OCR_DEADLINE_MS`), and sends a role module a file of at most 16 MiB (`LF_ROLE_FILE_MAX_BYTES`). The file reaches the module as base64 in the call, and the module holds it in memory (one copy may hold 1 GiB). A run's requests are not counted against `maxRunRequests` for a role module; its cost is the only meter.

## What it does not do yet

- It has no Google Cloud mode (a service account, a project and a region); the npm package `@listen-fire/document-ai` is the module for that.
- A request that has timed out is abandoned, not ended: the component's `fetch` takes no abort signal, so the module stops waiting and asks again while the first request may still be running.
- It reads a file inline only. It does not use the API's file upload, so a file past `max_file_bytes` is refused, not uploaded.
- It does not refuse a priced model that is not a chat model (`gemini-embedding-001` is in the price table); such a line is accepted and fails at the vendor.
- It reads no image of type `image/gif`, which the old Node form (`@listen-fire/models`) passed to the vendor.

## Building and testing

```
corepack pnpm --filter @lf/ocr-gemini-module build:component
pnpm --filter @lf/ocr-gemini-module test
```

The build writes `dist/ocr-gemini.wasm`. `listen-fire modules test .`, run in this folder after the build, judges the module on the ocr role's cases against a fake Gemini API (`__test__/serve_fake.ts`, started from the `lf.kit` block of `package.json`; it needs no key or network). The tests run against a fake Gemini API on this machine (`__test__/fake_gemini_api.ts`); no test calls Google. The tool tests (`apps/cli/src/__test__/ocr_gemini.test.ts`, and the ocr cases in `slot_conformance.test.ts`) run `listen-fire` against the built component and the same fake.

## Licence

Apache License 2.0 (`LICENSE`).
