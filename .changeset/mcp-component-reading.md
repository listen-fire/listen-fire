---
"@listen-fire/mcp": patch
---

The MCP module reads a server's answer the way a WebAssembly component's fetch gives it, so the same client runs in a component. A request from the server (other than a ping) now fails the call at once, naming what the server asked for and that this module does not speak it; before, the client read past it, and a server that waited for the answer held the call until the time limit. An answer the server breaks off now says which answer broke off, where it said only "terminated". One event of an event stream is bounded on its own (by default 4 MiB, the bound on a whole answer).
