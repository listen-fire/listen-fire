---
"@listen-fire/embed": patch
"@listen-fire/module-kit": patch
---
`loadInstalledModules` and `loadVerifiedModules` load the installed modules of the models, judge, files and ocr roles that `roles` names, one for each role as lf.yaml's `core:` names it, with its settings (`roles: { models: { module: '@lf/anthropic', settings } }`), and `createEmbeddedHost` fills the engine's parts from them. An installed role module that no role names is not loaded. The role lenders and `loadRoleBytes` are exported by `@listen-fire/embed`. A run that asks a model with no models role fails with `MODELS_ROLE_EMPTY`. In the module kit, a judge component that declares `models` is lent the models role through `loadRoleBytes`'s `models`; a module of another role that declares it is refused in listen-fire's words.
