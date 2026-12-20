---
"@listen-fire/mcp": minor
---

Six numbers of a connection to an MCP server are now settings, with today's number as the default: `request_timeout_ms` (60000), `answer_bytes` (4 MiB), `event_bytes` (4 MiB), `redirects` (5), `tool_pages` (100) and `tools_listed` (10000). A call that passes one fails naming the setting that raises it, and a request redirected more often than `redirects` now fails saying so. Give them at connect with `--setting`.
