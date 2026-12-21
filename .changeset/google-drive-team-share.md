---
"@listen-fire/google-drive": minor
---

A spreadsheet made by a write is shared with the team's email addresses. When sharing failed, the module wrote a line to its log and the run succeeded, so a spreadsheet could be left unshared with nobody told. The run now fails, saying the spreadsheet was made and who it was not shared with: "Google Sheets: creating the spreadsheet 'Report' made the spreadsheet <id>, but sharing it with ann@example.com failed or may not have happened: …". `listen-fire runs rerun` refuses to run it again.

An address in the team's emails that is not an email address used to be skipped. It now fails the write before the spreadsheet is made.

### Breaking

- A run whose share of a new spreadsheet failed used to succeed and now fails, naming the spreadsheet.
- A team email with no `@` used to be skipped and now fails the write, naming it, before anything is made.
