---
"@listen-fire/engine": patch
---

The Rust host shim reads a recorded run's trace: the recording option reaches the engine through `RunInput`, and every recorded entry kind (with its address and place, a write's `writeIndex`, a gate's `reads`, a block's `landed`) is validated and handed to the host's trace. A trace of another run-trace version is refused by name. Without the option the trace is as it was.
