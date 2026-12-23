---
"@listen-fire/embed": patch
---
`createEmbeddedHost` takes `fileStore` and `fileLimits`, so a module that declares `files` runs in the embedded host. It refuses such a module when it is given no store. `memoryFileStore`, `ModuleFileStore` and `FileLimits` are exported from the package.
