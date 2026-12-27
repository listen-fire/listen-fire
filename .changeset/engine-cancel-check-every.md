---
"@listen-fire/engine": patch
---
A host that can cancel a run is asked whether it was cancelled before the first statement of each segment, before every other request the run makes of it, and at least once every 256 statements, where it was asked before every statement. After a cancel, up to 256 more statements that make no request may run before the run stops; no read, write, link, wait or fire happens after the ask that follows the cancel. `RunMovementInput.cancelCheckEvery` sets another number.
