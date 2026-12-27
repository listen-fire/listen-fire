---
"@listen-fire/engine": patch
---
A host that can cancel a run is asked whether it was cancelled as each segment starts, before a statement that follows 256 statements with no ask between, and before a request the run makes of it, except the first request of a statement whose own ask, made just before it, answered no; before, it was asked before every statement. After a cancel, up to 256 more statements that make no request may run before the run stops; no read, write, link, wait or fire happens after the ask that follows the cancel. `RunMovementInput.cancelCheckEvery` sets another number.
