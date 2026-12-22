# Changelog

## 0.2.0 - 2026-12-22

- The crate moves to 0.2.0 with listen-fire 0.18.0. Why: it is the host for WebAssembly modules, and its public items changed since 0.1.0 (the request limits, the models door, the network and file doors, `StateError`), so 0.1.0 on crates.io is not the code listen-fire 0.18.0 builds against.
- `StateStore`'s methods answer `Result<_, StateError>` where they answered `Result<_, String>`: `StateError::Refused(text)` is a refusal the module reads in those words (a limit, a value that is not JSON, a cursor the store never gave), and `StateError::Failed(text)` is a failure the host logs and the module reads only as `the module state store failed`. A store of your own changes each `Err(text)` to `Err(StateError::Failed(text))`, or to `StateError::Refused` for a refusal. `compare_and_set` compares `expected` as JSON, as `same_json` does, so a respelled value matches.
