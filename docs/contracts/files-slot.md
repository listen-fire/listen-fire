# The files slot's methods

Part of [the adapter protocol](adapter-protocol.md), version 2 (an addition within it; no version of its own).

A files module keeps the documents a host's runs make and read. listen-fire ships `files=@builtin/local` (the project's `.lf/files/`). Another (`@listen-fire/s3-files`: a bucket of AWS S3, Google Cloud Storage, R2 or MinIO) is a module listen-fire starts, or reaches at its URL, over [the transport](adapter-protocol.md#transport), installed with `slot: files` and named in `core: { files: … }`.

## Methods

Bytes ride the envelope as base64: no streaming. A file through a files module is at most 16777216 bytes (16 MiB). listen-fire refuses a larger one by the module's name before the module is called, whether the size was declared or counted as the bytes arrived, and refuses a `files.open` answer larger than that.

| method | params | result |
|---|---|---|
| `files.put` | `{ tenant, name, contentType, bytes }` | the stored file's descriptor |
| `files.owns` | `{ objectUri, tenant }` | boolean: the tenant stored it |
| `files.open` | `{ objectUri }` | `{ bytes }` |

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
- **A host reads only what a tenant owns**: it asks `files.owns` before `files.open`.
- **A file's own limit** is 104857600 bytes (100 MB) wherever it is kept; the 16 MiB above is the smaller limit that applies through a module.
- **A refusal**: `files.open` of a document never stored is refused (any code).
- Shapes: `packages/engine-contracts/slots/files.ts`.

## Conformance

`filesSlotCases` and `commonSlotCases('files', …)` (`@listen-fire/module-runtime/module-wire`, re-exported by `movement-engine/public/module-wire`); `apps/cli` runs them against `listen-fire --contract-files`.

## Changes

- **2026-10-19** (within adapter protocol 2): the files slot's methods, and modules filling it over the transport.
- **2026-12-16** (within adapter protocol 2): a file through a files module is at most 16777216 bytes, refused by the host before the module is called.
