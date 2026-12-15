---
"@listen-fire/module-kit": patch
---

A judge component's `componentModels` no longer reads a cost from the host's answer: the host hands a judge none from 0.18.0, and charges each call it makes to the run itself. `modelsAnswering` builds the models a module reaches from one function that answers a request, cost or none; `modelsAsking` is built on it and still charges each answer's cost.
