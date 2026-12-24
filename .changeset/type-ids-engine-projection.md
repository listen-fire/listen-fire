---
"@listen-fire/engine": patch
"@listen-fire/engine-contracts": patch
---
The engine's schema projection (what an embedder's `introspectAdapter` builds a catalog through) keys every type by its module's own id and shows its name beside it where the two differ, as `listen-fire` does: two types of one name in one connection are two types. `introspectAdapter` refuses a module that lists two different types under one id, in the tool's words (`oneTypePerId`, new in engine-contracts). A module whose ids are its names gets the catalog it had.
