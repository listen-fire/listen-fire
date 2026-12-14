---
"@listen-fire/engine": minor
---

`RpcLimiter` speaks the limiter slot's wire of 0.18.0: a throttle sends how long (`{ key, forMs }`) and a refusal is read from how long (`{ granted: false, retryAfterMs }`), each turned into an instant by this process's clock, because a limiter module may keep another clock. A refusal with no `retryAfterMs` (a limiter of the earlier wire) is refused by name. The `Limiter` interface keeps instants. `holdForMs`, `grantOf`, `heldUntil` and `wireGrant` are the conversions, for a host and for a limiter served from TypeScript.
