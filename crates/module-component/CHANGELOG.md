# Changelog

## Unreleased

- `StateStore`'s methods answer `Result<_, StateError>` where they answered `Result<_, String>`: `StateError::Refused(text)` is a refusal the module reads in those words (a limit, a value that is not JSON, a cursor the store never gave), and `StateError::Failed(text)` is a failure the host logs and the module reads only as `the module state store failed`. A store of your own changes each `Err(text)` to `Err(StateError::Failed(text))`, or to `StateError::Refused` for a refusal. `compare_and_set` compares `expected` as JSON, as `same_json` does, so a respelled value matches.
