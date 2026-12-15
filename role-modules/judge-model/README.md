# judge=@lf/model

The judge role answered by a language model, as a TypeScript module that the module kit builds into a WebAssembly component. When a program's fuzzy write finds more than one candidate and the rules cannot tell which is the same record, listen-fire asks the judge, and this judge asks a model.

- It exports `lf:module/judge@0.1.0` and answers `judge.arbitrate` ([the judge slot's methods](../../docs/contracts/judge-slot.md)).
- Its decision rules and prompts are held to a recording of 86 cases (`__fixtures__/replay.json`), made before the judge became a module: the same decisions and the same prompts, byte for byte. The plain code is held to all 86 cases. The built component is held to 40 of them, because the other 46 go down paths the component does not ship (45 need a setting from the environment, and 1 is the budget case).
- It asks its one model call of the host's models role (`lf.capabilities: ["models"]`), so it runs on whichever installed models module fills that role. It names no key and is given none.
- It sends the model the record being written and the candidates' records, and nothing else.
- listen-fire charges what each call cost to the run whose judgment asked it, and checks that run's budget before each call. The judge's own answer reports no cost.
- A model call that fails declines the match (a new record is created) and says why, in the answer's `judgeUnavailable`.
- It reads no settings, no environment and no files: the prompts are bundled into the component as text when it is built.

## What it leaves out of the recording

- It has no Jev client: a generative model decides every question.
- It has no spend meter of its own: listen-fire charges each call to the run.

## Build and test

- `node build.mjs` writes `judge-model.wasm` beside this file.
- `pnpm test` plays the recording through this module's rules, and serves the judge slot's conformance cases.
