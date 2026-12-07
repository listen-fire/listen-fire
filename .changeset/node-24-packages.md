---
"@listen-fire/affinity": patch
"@listen-fire/airtable": patch
"@listen-fire/anthropic": patch
"@listen-fire/attio": patch
"@listen-fire/dealroom": patch
"@listen-fire/document-ai": patch
"@listen-fire/dropbox": patch
"@listen-fire/email": patch
"@listen-fire/evertrace": patch
"@listen-fire/forms": patch
"@listen-fire/github": patch
"@listen-fire/gmail": patch
"@listen-fire/google-drive": patch
"@listen-fire/google-sheets": patch
"@listen-fire/granola": patch
"@listen-fire/jev": patch
"@listen-fire/judge-llm": patch
"@listen-fire/mcp": patch
"@listen-fire/models": patch
"@listen-fire/pdf": patch
"@listen-fire/postgres-limiter": patch
"@listen-fire/s3-files": patch
"@listen-fire/slack": patch
"@listen-fire/stripe": patch
"@listen-fire/system": patch
"@listen-fire/telegram": patch
"@listen-fire/wake-cloud-tasks": patch
"@listen-fire/web": patch
"@listen-fire/webhook": patch
"@listen-fire/whatsapp": patch
"@listen-fire/authoring-mcp": patch
"@listen-fire/embed": patch
"@listen-fire/fake-channels": patch
"@listen-fire/file-text": patch
"@listen-fire/files-s3": patch
"@listen-fire/handbook": patch
"@listen-fire/model-providers": patch
"@listen-fire/module-kit": patch
"@listen-fire/module-runtime": patch
"@listen-fire/ocr-google": patch
---

Needs Node 24.20 or later: `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`). The language reads a URL as Node 24's parser does, and Node 22's answers some hosts differently (the core's CHANGELOG, under its next patch).
