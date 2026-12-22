# files=@lf/s3

The files role (the store behind stored and fired files) filled by an S3 compatible store, as a TypeScript module that the module kit builds into a WebAssembly component. It replaces the Node form, the npm package `@listen-fire/s3-files` (a repository of its own); it uses no AWS SDK and reads no AWS role, environment variable or file of the machine.

- It exports `lf:module/files@0.1.0` and answers `files.put`, `files.owns`, `files.open` and `files.delete` ([the files slot's contract for an installed module](../../docs/contracts/files-slot.md#an-installed-module)).
- Every call carries one `key` that the host built (`<tenant>/<uuid>/<name>`). The module stores an object under exactly that key, behind the connection's `key_prefix` when it has one, and reads, checks and deletes exactly that key. It never builds a key from anything else, never lists the bucket, and never follows a redirect: a redirect answer is a refusal that names the settings to check.
- The host already checks every key. The module checks again, because it is the last hand before the store: a key with a `..` part, an empty or `.` part, a leading `/`, a NUL or another control character is refused as `bad_key` before any request.
- `files.put` is one `PUT` of the whole file. It answers `{ key }`. `files.owns` is a `HEAD` (`{ owns }`; a 404 is `false`). `files.open` is a `GET` (`{ key, bytes }`; a 404 is `not_found`). `files.delete` is a `DELETE`; S3 answers 204 for an object that is not there, and a store that answers 404 is read as `not_found`, which the host counts as done.
- The bytes cross as base64 in the call, as the contract says. The module holds each file in memory while its call runs, so one file for each call in flight.

## What is stored where

Under the bucket named by `bucket`, at `<key_prefix>/<tenant>/<uuid>/<name>`, where the part after the prefix is the host's key. Without a `key_prefix` the key begins at the bucket's top. The content type is the file's, sent in `Content-Type`.

## Adding it

Add it, then connect it with a bucket, a region and a key pair. Its settings are below.

```
listen-fire add files=@lf/s3
listen-fire connect files=@lf/s3
```

Then name it in `lf.yaml`: `core: { files: "@lf/s3" }`.

## Settings

Every number the module fixes has a default and an override on the connection. An override that is not a positive whole number fails the connection by the setting's name (at `listen-fire connect` and `check`); it is never replaced by the default. An empty one is the default.

- `bucket`: the bucket's name (3 to 63 lower case letters, digits, dots and hyphens). Required.
- `region`: the bucket's region, such as `eu-west-1`. Requests are signed for it. Required.
- `access_key_id` (secret) and `secret_access_key` (secret): the keys every request is signed with. Both are required. Without them the connection fails with `files on S3 need access_key_id and secret_access_key; listen-fire 0.18 reads no AWS role from the machine`.
- `key_prefix` (optional): a folder in the bucket that every object goes under. Default: none.
- `path_style` (optional): `true` puts the bucket in the address path (`https://s3.<region>.amazonaws.com/<bucket>/<key>`) rather than its host name (`https://<bucket>.s3.<region>.amazonaws.com/<key>`). Default `false`. A bucket whose name has a dot needs it, as its certificate does not cover the host name.
- `max_file_bytes` (optional): the most bytes of one file put or opened. Default 16777216, the host's own cap (`LF_ROLE_FILE_MAX_BYTES`), which applies first.
- `request_timeout_ms` (optional): how long one request to the store may take. Default 100000, under the 120 seconds the host gives a files call (`LF_ROLE_FILES_DEADLINE_MS`).
- `max_tries` (optional): how many times in all one request is tried (see "Tries" below). Default 4. `1` tries once.
- `retry_wait_ms` (optional): the wait before the second try when the store sent no `Retry-After`, in milliseconds. Default 1000.
- `retry_growth` (optional): what each wait is multiplied by after the first. Default 4, so the waits are 1, 4 and 16 seconds.
- `retry_after_cap_ms` (optional): the longest a `Retry-After` from the store is waited out, in milliseconds. Default 10000.
- `call_budget_ms` (optional): the longest one call (a put, an open, an owns or a delete) may take from its first request to its answer, tries and waits together, in milliseconds. Default 100000, under the 120 seconds the host gives a files call. `request_timeout_ms` may not be more than it; the connection fails by name if it is. A try is cut at what is left of the budget.
- `base_url_override` (asked by `listen-fire connect` for every role module that reaches a vendor): the address of a store that is not AWS (MinIO, Cloudflare R2, a test fake), such as `http://127.0.0.1:9000`. The bucket is then always in the path, after the address's own path. The module is lent that address's origin besides the hosts below.

listen-fire runs at most 8 calls at once on one copy of a files module (`LF_ROLE_FILES_CALLS_IN_FLIGHT`). A call past that waits its turn within its 120 seconds, and fails saying it waited for its turn if the time runs out first, at that moment even while every place is held. At most 32 calls may wait (`LF_ROLE_FILES_CALLS_WAITING`); one that arrives past that is refused at once saying the module is busy.

## What it reaches

The manifest declares `reachesAnyHost` with the sentence "An S3 bucket's address holds its bucket and region, which the operator chooses." So the host lets the module send a request to any host over HTTPS on port 443, and to the origin of `base_url_override`. A request goes to the AWS address built from the `bucket`, `region` and `path_style` settings, or to the override; the module sends nothing anywhere else, but the host does not hold it to that address. The module writes no log lines.

## Requests and secrets

Each request carries `Authorization`, `x-amz-date` and `x-amz-content-sha256` (the SHA-256 of the body, computed by the module) and is signed with SigV4 for the `s3` service, with the kit's `sha256` and `hmacSha256`. The secret key is not sent. A failure's text holds the store's own error code and message with every run of 6 or more characters of either key taken out; a store that sends a key back in another form (encoded, reversed, split apart) is not caught.

## Tries

Every request (put, owns, open, delete) is tried again when the store answers 429 or a status of 500 or more, or does not answer (the connection was cut or refused, or `request_timeout_ms` passed). Any other answer is final at once. A try is the same request again: the same key and the same bytes, signed afresh with a new `x-amz-date`. A put of the same bytes to the same key is the same object whether or not an earlier try stored it, so trying again is sound. There are at most `max_tries` tries in all. Before the next try the module waits the store's `Retry-After` (whole seconds, up to `retry_after_cap_ms`); with none, it waits `retry_wait_ms`, then that times `retry_growth` for each try after. The waits and the tries together stay within `call_budget_ms`: a try is cut at what is left of it, and when the wait before the next try would use up what is left, the module does not wait and does not try again. It answers as it does when the tries are used up, and the refusal's text says the budget was reached and after how many tries, so a store that never answers gets an answer from the module before the host's 120 seconds for the call.

A put may have stored the object when a try was sent and not answered (the connection was cut or refused, or `request_timeout_ms` passed), or when the store answered a status of 500 or more (S3 can keep the object and still answer 500 or 503). When the tries are used up and any try of the put was like that, the module answers the code `may_have_stored`, and the host keeps the file's row; `listen-fire files collect` then deletes the object. A put refused before it was sent (its request is built whole, signature and headers, before anything is sent), one whose every try the store answered 429, or one the store answered with a status under 500 and no try was uncertain, is an ordinary refusal and the host forgets the row.

## What it does not do

- It does not do a multipart upload: a file is one `PUT`, so a file past the 5 GB S3 takes for one request is not stored (the 16 MiB default is far below it).
- It does not read a temporary session token: the keys are long lived access keys.

## Building and testing

```
corepack pnpm --filter @lf/files-s3-module build:component
pnpm --filter @lf/files-s3-module test
```

The build writes `dist/files-s3.wasm`. `listen-fire modules test .`, run in this folder after the build, judges the module on the files role's cases against that same fake, started by `__test__/serve_fake.ts` from the `lf.kit` block of `package.json` (it needs no AWS account, key or network). The tests run against a fake S3 on this machine (`__test__/fake_s3.ts`) that checks every request's signature against made up keys; no test calls AWS. The signing is checked against the worked examples of the S3 API reference. The tool tests (`apps/cli/src/__test__/files_s3.test.ts`, and the files cases in `slot_conformance.test.ts`) run `listen-fire` against the built component and the same fake.
