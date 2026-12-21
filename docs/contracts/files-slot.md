# The files slot's methods

Part of [the adapter protocol](adapter-protocol.md), version 2 (an addition within it; no version of its own).

A files module keeps the documents a host's runs make and read. listen-fire ships `files=@builtin/local` (the project's `.lf/files/`). Another (`@listen-fire/s3-files`, an npm package in a repository of its own: a bucket of AWS S3, Google Cloud Storage, R2 or MinIO) is a module listen-fire starts, or reaches at its URL, over [the transport](adapter-protocol.md#transport), installed with `slot: files` and named in `core: { files: … }`.

## Methods

Bytes ride the envelope as base64: no streaming. A file through a files module is at most 16777216 bytes (16 MiB). listen-fire refuses a larger one by the module's name before the module is called, whether the size was declared or counted as the bytes arrived, and refuses a `files.open` answer larger than that. It refuses a file whose content type is longer than 255 bytes or holds a control character the same way, by the file's name, before the file is kept anywhere.

| method | params | result |
|---|---|---|
| `files.put` | `{ tenant, name, contentType, bytes }` | the stored file's descriptor |
| `files.owns` | `{ objectUri, tenant }` | boolean: the tenant stored it |
| `files.open` | `{ objectUri }` | `{ bytes }` |
| `files.delete` | `{ objectUri, tenant }` | nothing: the file is gone |

```ts
type StoredFile = {
  __brand: 'FileRef';
  name: string;
  contentType: string;
  size: number; // bytes
  source: { store: 'document'; objectUri: string };
};
```

- **`objectUri`** is the module's own handle. Two puts of one name are two documents.
- **A host reads only what a tenant owns**: it asks a module run as a process `files.owns` before `files.open`.
- **A file's own limit** is 104857600 bytes (100 MB) wherever it is kept; the 16 MiB above is the smaller limit that applies through a module.
- **A refusal**: `files.open` of a document never stored is refused (any code).
- **`files.delete` is optional** for a module run as a process, offered by listing it in the manifest's `methods`. `listen-fire files collect` deletes a file a module holds only through it, passing the objectUri the module named at `files.put` and the tenant of the file's row. A delete of an object that is not there answers with the code `not_found` (or succeeds): either counts as done. Any other failure leaves the file's row, and the collector goes on to the next file. A module that does not list `files.delete` has nothing deleted from it, and no row for a file it holds is deleted.
- **A module that moves a file's bytes as a stream** is a different thing from a files module: [module-files.md](module-files.md) says which calls it is lent, the limits, and when `listen-fire files collect` deletes a stored file through `files.delete`.
- Shapes: `packages/engine-contracts/slots/files.ts`.

## An installed module

A module installed under the files role (`files=@publisher/name`, a WebAssembly component) is asked by a key the host builds, `<tenant>/<uuid>/<name>`, never by a handle of its own, and must list all four methods.

| method | params | result |
|---|---|---|
| `files.put` | `{ key, contentType, bytes }` | `{ key }`, the key asked |
| `files.owns` | `{ key }` | `{ owns }` |
| `files.open` | `{ key }` | `{ key, bytes }`, the key asked |
| `files.delete` | `{ key }` | nothing; `not_found` counts as done |

- **The host checks a read itself**: a tenant reads only a key of its own that its table of stored files has a row for, and an opened file only at the size the row records; the module is asked no `files.owns` for it.
- **A put the store may hold**: the module answers `files.put` with the code `may_have_stored` when the request was sent and no answer came, the answer could not be read, or the store answered a status of 500 or more; the host then keeps the file's row, as for a put that ended with no answer, and `listen-fire files collect` deletes the key, while any other code tells the host nothing was stored.

## Conformance

`filesSlotCases` and `commonSlotCases('files', …)` (`@listen-fire/module-runtime/module-wire`, re-exported by `movement-engine/public/module-wire`); `apps/cli` runs them against `listen-fire --contract-files`. Behind `listen-fire --contract-files-slot` the host's file store keeps no table of stored files, so a `files.open` there is not checked against the size a row records, and a tenant is held to its files only by the handle's shape.

## Changes

- **2026-10-19** (within adapter protocol 2): the files slot's methods, and modules filling it over the transport.
- **2026-12-16** (within adapter protocol 2): `files.delete`, optional, for the collector of stored files.
- **2026-12-16** (within adapter protocol 2): a file through a files module is at most 16777216 bytes, refused by the host before the module is called.
