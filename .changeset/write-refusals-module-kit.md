---
"@listen-fire/module-kit": patch
---

A module refuses a write with a declared kind: `refusals: [{ kind, description, fields }]` on a record type's descriptor, and `throw new WriteRefusedError({ kind, message, fields })` from `createRecord` or `updateRecord`, only when nothing changed in the service. It answers `write_not_applied` with the kind and fields beside the code, a refusal found down an error's cause chain answers with its own message, and a module's own subclass of a write error keeps its classification under any name.
