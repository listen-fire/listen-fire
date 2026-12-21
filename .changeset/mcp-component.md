---
"@listen-fire/mcp": minor
---

The MCP module runs as a WebAssembly component (`dist/mcp.wasm`), so `listen-fire connect @lf/mcp` installs it as one and no Node process runs beside it. It reaches one address: the origin (scheme, host and port) of the `url` in the credential, and nothing else. The credential's `url` field keeps its name. The host's `fetch` answers once a whole body is in (or its first megabyte), so a server that keeps its event stream open after the result holds the call until the `request_timeout_ms` limit (60 seconds by default); the call then fails with `the server did not answer tools/call within 60000 ms; a server that answers with an event stream must end the stream after the result (raise the setting request_timeout_ms)`. The client does not resume streams, answer a request from the server, speak the older HTTP and server sent events transport, or find OAuth endpoints from the server; a server that needs one fails by name.
