---
"@listen-fire/embed": patch
---

The reader of `lf.lock` reads a Node module's entry (`node` in place of `source`, `digest`, `checksum` and `manifest`) as listen-fire does, and `loadInstalledModules` and `verifyInstalled` refuse it by name with `MODULE_KIND_NOT_INSTALLABLE`, naming its npm package and saying the embedding does not start Node modules. It was refused as a field written by a newer listen-fire (`LOCK_FIELD_UNKNOWN`), which was false.
