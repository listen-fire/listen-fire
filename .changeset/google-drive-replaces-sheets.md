---
"@listen-fire/google-drive": patch
---

The manifest says Google Drive replaces `google_sheets` (`replaces: ['google_sheets']`), so `listen-fire check` answers a program that still imports or connects `google_sheets` with `MOV_ADAPTER_RETIRED`, naming `google_drive` and `listen-fire credential add --module @lf/google-drive`.
