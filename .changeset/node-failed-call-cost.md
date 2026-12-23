---
"@listen-fire/engine": patch
"@listen-fire/embed": patch
---
A Node host charges a priced call that failed after it was billed by the route listen-fire uses: the meter throws the failure with what the call spent (`PricedCallFailed`), and the host answers the engine `{ error, cost }`, so the run's spend and its cap count it and the run fails with the call's own failure. The embedded host keeps a failed run's spend in its store. An extraction and a judge's ask over a models role (`modelsOverRole`) make listen-fire's price floor and no-cost checks, by the client a module's ask uses.
