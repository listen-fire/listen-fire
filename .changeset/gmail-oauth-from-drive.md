---
"@listen-fire/gmail": patch
---

Gmail reads Google's sign in constants from `@listen-fire/google-drive`, where it read them from `@listen-fire/google-sheets`. Google Sheets is now part of the Google Drive module, and listen-fire 0.18 removes `@listen-fire/google-sheets`. Nothing changes for a program.
