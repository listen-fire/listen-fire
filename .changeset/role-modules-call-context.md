---
"@lf/models-anthropic-module": patch
"@lf/models-gemini-module": patch
"@lf/models-openai-module": patch
"@lf/ocr-gemini-module": patch
"@lf/files-s3-module": patch
---
The module reaches its vendor through each call's own `ctx.fetch` and reads the base URL from the call's `ctx.config.baseUrlOverride`, so every request it sends names the call it belongs to. It no longer imports `baseUrlOverride` from the host. Built this way, it loads in a Node host as well as in listen-fire.
