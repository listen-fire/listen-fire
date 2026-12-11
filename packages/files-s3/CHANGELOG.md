# @listen-fire/files-s3

## 0.12.9

### Patch Changes

- ab76c34: Needs Node 24.20 or later: `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`). The toolchain and its tests run on Node 24 only (the core's CHANGELOG, under its next patch).

## 0.12.8

### Patch Changes

- The same contents as 0.12.7, which npm left staged and never published: an upload aborts when its source stream dies, instead of hanging.

## 0.12.7

### Patch Changes

- bb39a27: An upload whose source stream fails part-way now fails with the source's error, where before the PUT waited forever for the rest of its declared length. The body is built with `stream.pipeline`, and its error aborts the send.

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
