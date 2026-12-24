---
"@listen-fire/engine": patch
---
The engine's schema projection (what an embedder's `introspectAdapter` builds a catalog through) describes every type a module's record field holds, a type the module marks not readable too, as `listen-fire` does. Before, such a catalog was refused at load, because the field named a type the catalog did not describe.
