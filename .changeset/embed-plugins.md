---
"@listen-fire/embed": patch
---
`createEmbeddedHost` accepts a plugin module in `modules` as `{ plugin, package }`: its functions are listed in the catalog under their package with the spec the module's manifest holds, a call runs through `llm.transforms`, and a file a function makes is kept by `fileStore`. `loadInstalledModules` and `loadVerifiedModules` answer `Array<PackagedModule | PackagedPlugin>`: code that read `.module` off an element without narrowing needs `'module' in entry`.
