---
"@listen-fire/engine": patch
---
The models door (`answerModels`) answers listen-fire's refusals in its words: an ask whose budget is zero or less is answered 200 `{ error: { kind: 'budget', message }, cost: [] }` without asking the host's models, and a host whose models throw `HostModelNotLent(module)` is answered 403 `capability_not_lent`. `HostModelCall` may answer the budget's refusal.
