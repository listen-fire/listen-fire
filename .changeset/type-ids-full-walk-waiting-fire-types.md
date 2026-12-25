---
"@listen-fire/movement-lang": patch
---
The comparison of a waiting run's fires with the project's current text reads each field of a node a fire hands data to by the check's `resolvedType` stamp, as the engine's fire does. Narrow break: a field typed by a borrowed type (`type S = <pipeline-[:Deals]->.Stage>`, then `Stage: <S>`), or by a `type` of text or of a declared choice, took any value there in 0.18.1; a fire that may hand it a value outside that type is now a `MOV_WAITING_FIRE` finding. A field typed by a declared node leaves the fire uncompared.
