---
"@listen-fire/embed": patch
---
`verifyLockEntry({ name, entry, bytes })` checks one lock entry (the JSON text of `modules[name]` in `lf.lock`) against bytes a host keeps, `lockEntryText(lockText, name)` gives that text from `lf.lock`, and `loadVerifiedModules` loads the entries that were answered ready.
