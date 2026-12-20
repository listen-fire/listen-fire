---
"@listen-fire/mcp": patch
---

The MCP module reaches only the server in its credential's `url` field, on that address's own scheme, host and port: the package names `url` as its address field (`lf.addressField`) and no longer declares `lf.reachesAnyHost`.
