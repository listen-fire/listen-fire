---
"@listen-fire/module-kit": minor
"@listen-fire/module-runtime": patch
---

The kit builds a module that fills the models or the judge role as a WebAssembly component. A module declares `"lf": { "role": "models" }` (or `"judge"`) in its `package.json`; `lf-build-component` then builds it against that role's world, which exports `lf:module/models@0.1.0` (or judge) and imports what an adapter is lent: `fetch` and `log`. A models module declares no `lf.capabilities`; a judge may declare `models`, which builds it against the world that imports `lf:module/host-models@0.1.0`, and the kit's `componentModels` calls it. Its entry is `componentRole({ manifest, answer })` from `component/role_entry`, where `answer` is the same slot answer function a served slot module uses. Any other role named in `lf.role` fails the build and lists the roles the kit builds. `module-runtime` moves `answerSlotRequest`, `SlotAnswer` and `SlotRefusal` into a file free of Node (`module_wire/slot_answer`); `module-runtime/module-wire` exports them as before.
