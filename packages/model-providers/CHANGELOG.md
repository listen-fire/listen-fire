# @listen-fire/model-providers

## 0.12.8

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.12.7

### Patch Changes

- ab76c34: Needs Node 24.20 or later: `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`). The toolchain and its tests run on Node 24 only (the core's CHANGELOG, under its next patch).
- 72e3623: The package asks for zod 4.6.7, the version this repository already ran, where it asked for 4.1.12. An installed package no longer pulls in the older zod, and the types it ships (built against 4.6.7) type-check against the zod it installs.
- Updated dependencies [ab76c34]
- Updated dependencies [159338b]
- Updated dependencies [72e3623]
  - @listen-fire/anthropic@0.13.0

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
