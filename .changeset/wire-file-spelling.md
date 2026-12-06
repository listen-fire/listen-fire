---
"@listen-fire/engine-contracts": patch
"@listen-fire/engine": patch
---

`engine-contracts` holds a file's spelling on a module's wire: `DOCUMENT_STORE_OWNER`, `wireFileSource` and `wireFileRef` (the owner type and handle, never this side's credential or construction args). The engine's served-module client and module-kit's component host both use it.
