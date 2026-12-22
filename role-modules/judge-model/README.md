# judge=@lf/model

The judge role answered by a language model, as a TypeScript module that the module kit builds into a WebAssembly component. When a program's fuzzy write finds more than one candidate and the rules cannot tell which is the same record, listen-fire asks the judge, and this judge asks a model.

- It exports `lf:module/judge@0.1.0` and answers `judge.arbitrate` ([the judge slot's methods](../../docs/contracts/judge-slot.md)).
- Its decision rules and prompts are held to a recording of 86 cases (`__fixtures__/replay.json`), made before the judge became a module. `pnpm test` plays every case through this module's plain code and expects the same decision and the same prompts as the recording.
- It asks its one model call of the host's models role (`lf.capabilities: ["models"]`), so it runs on whichever installed models module fills that role. It names no key and is given none.
- It sends the model the record being written and the candidates' records, and nothing else.
- listen-fire charges what each call cost to the run whose judgment asked it, and checks that run's budget before each call. The judge is not handed the cost of those calls, and its own answer reports none.
- A model call that fails declines the match (a new record is created) and says why, in the answer's `judgeUnavailable`.
- It reads no settings, no environment and no files: the prompts are bundled into the component as text when it is built.

## Adding it

```
listen-fire add judge=@lf/model
```

Then name it in `lf.yaml`: `core: { judge: "@lf/model" }`. It has no settings to connect. The models role it asks must be filled and connected ([the judge slot](../../docs/contracts/judge-slot.md)).

## The kit's test run

`listen-fire modules test .` gives this judge a stand-in models role that answers what `lf.kit.models` in `package.json` declares, and judges four things. A question is answered with a candidate or with none. The judge asks through the host, and each call is charged once. It declines, naming why, when the models role fails every call. It picks none when the models role answers text it did not ask for. The run never judges whether a verdict picks the right record, because the stand-in answers whatever the block says; that stays with the recording above.

## What it leaves out of the recording

- It has no client of Jev, the outside service the Node judge could ask whether two records are the same. A language model decides every question.
- It has no spend meter of its own: listen-fire charges each call to the run.

## Build and test

- `corepack pnpm build:component` writes `dist/judge-model.wasm`.
- `pnpm test` plays the recording through this module's rules, and serves the judge slot's conformance cases.
