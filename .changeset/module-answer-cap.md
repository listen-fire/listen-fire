---
"@listen-fire/engine": minor
---

`listen-fire` refuses one answer from a module above `maxAnswerBytes` (`lf.yaml`, 16777216 bytes by default) with `ModuleAnswerTooLarge`. It holds for the adapter and plugin calls a run makes, from a module served as its own process and from a WebAssembly module. It does not hold for a role module's answers or for the bytes of a file. A write whose answer is refused after the request was sent reads as one that may have been applied, so `listen-fire runs rerun` needs `--force`. A value that cannot be read stops `listen-fire` when it starts, naming the setting.

### Breaking

- From 0.18.0 an answer from a module is read only up to `maxAnswerBytes`; before, it was read whole with no bound. Why: an answer read whole could be of any size. What to change: nothing, unless a module answers more than 16 MiB; then page the list in the module, or write `maxAnswerBytes` in `lf.yaml`.
