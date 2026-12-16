---
"@listen-fire/mcp": patch
---

The MCP module no longer uses the vendor SDK: it speaks the streamable HTTP transport itself (initialize, tools/list, tools/call, over the fetch the host gives it), so it carries no dependency and no `node:crypto` import. A program and a connection read the same. A server's answer is now bounded: an answer over 4 MiB, or a request not answered in 60 seconds, fails with an error that says which, and a server's malformed answer fails with a plain description of what it sent. An error from the server reads as "HTTP 500 from the server: …" where the SDK wrote "Streamable HTTP error: Error POSTing to endpoint: …".
