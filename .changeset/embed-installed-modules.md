---
"@listen-fire/embed": minor
---

`loadInstalledModules(folder)` loads what `listen-fire install` wrote. It checks `lf.lock` and `lf-modules/` with no network, then loads each module from the bytes it checked, ready for `createEmbeddedHost`. One refused module fails the whole load, by name. `createEmbeddedHost` now refuses two modules of one adapter type, naming both. The `@listen-fire/engine-contracts` peer floor rose because this needs the lock format's version and the current adapter protocol minor from that package, which arrive in its next release.
