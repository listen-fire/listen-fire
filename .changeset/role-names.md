---
"@listen-fire/embed": minor
"@listen-fire/engine-contracts": minor
---

The embed reader reads `lf.lock` formats 1 and 2, and a module's written name, `role=@scope/name`, as a lock key and as a folder under `lf-modules/`. A manifest may hold `role`. A key under `@builtin/` is refused, and a format 1 lock with a role key is refused. `loadInstalledModules` refuses to start a module that fills a role (`MODULE_ROLE_NOT_SUPPORTED`), since this release has no contract for one. `MODULE_LOCK_VERSION` is 2, and the `module-lock` contract supports formats 1 and 2. A reader of an earlier release refuses a format 2 lock with `LOCK_FORMAT_UNKNOWN`.
