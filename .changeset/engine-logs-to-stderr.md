---
"@listen-fire/engine": patch
---

The engine's log lines go to stderr by default, never stdout, which belongs to the program that embeds it; `routeEngineLogsTo` takes them as before. The line each run logs (`movement engine: engine=rust run=… outcome=…`) is at debug, so outside development it is not logged at all.
