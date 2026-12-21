# @lf/judge-model

## 0.1.0

- The judge role filled by a language model: `judge=@lf/model`. First released with listen-fire 0.18.0, as an installed module. It answers `judge.arbitrate`: when a write finds more than one candidate record and the rules cannot tell which is the same, it asks a model.
- It asks its one model call of the host's models role (`lf.capabilities: ["models"]`), so it names no key and has no settings to connect. listen-fire charges each call to the run whose judgment asked it.
- A model call that fails declines the match (a new record is created) and says why, in the answer's `judgeUnavailable`.
- Its decision rules and prompts are held to a recording of 86 cases made before the judge became a module.
