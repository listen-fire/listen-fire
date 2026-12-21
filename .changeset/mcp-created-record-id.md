---
"@listen-fire/mcp": patch
---

Breaking: the form of a created record's id changed. A tool call used to give its record a new random id each time (`create_issue:<uuid>`); the id is now the tool's name and a short digest of what the server answered (`create_issue:3f2a9c0d41b7e865`), so a call made again with the same answer reads as the same record. A program that kept an old id will not match a new one.

The id names the answer, not the created thing: a tool that answers the same words every time (such as "Done.") gives every call of that tool the same id.
