---
"@listen-fire/embed": minor
---

`loadInstalledModules(folder)` loads what `listen-fire install` wrote: it checks `lf.lock` and `lf-modules/` with no network, then loads each module from the bytes it checked, ready for `createEmbeddedHost`. One refused module fails the whole load, by name. `createEmbeddedHost` now refuses two modules of one adapter type, naming both. The `@listen-fire/engine-contracts` peer floor rose to 0.16.6, because `loadInstalledModules` reads `MODULE_LOCK_VERSION` and adapter protocol minor 11, which no earlier release has.
