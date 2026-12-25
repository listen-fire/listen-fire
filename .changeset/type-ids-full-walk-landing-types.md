---
"@listen-fire/movement-lang": patch
"@listen-fire/engine": patch
"@listen-fire/embed": patch
---
A listen's landing and a fire's payload node take each field as the check typed it. The wasm `landing_node`, and `landing_misfits` given a source, take an optional `types`: the check's `resolvedType` stamps of the source, which `landingTypesOf` picks from a check's answer; `landingNode` and `landingMisfits` take it too. The embedded host keeps them when it saves a program, as the optional `SavedProgram.landingTypes`, and reads each landing by them. Narrow break: handed no types, a node whose field borrows a type from a system (`type S = <pipeline-[:Deals]->.Stage>`, then `Stage: <S>`; in place; or a `type` of one) is not read, and says that the field has a type only the check resolves and to save the program again under this release. 0.18.1 read such a field as any value. So on an embedded host a program saved before 0.18.2 whose listen states such a node runs nothing on that listen until it is saved again; its other listens run as before. Every other field type reads as it did.
