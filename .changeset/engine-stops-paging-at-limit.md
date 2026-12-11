---
"@listen-fire/movement-lang": patch
"@listen-fire/engine": patch
"@listen-fire/engine-contracts": patch
---

A walk the engine limits stops asking a module for pages once it has the records its `LIMIT` needs, when the module reads page by page, the `LIMIT` is a number, zero or more, the edge declares no count, and the `ORDER BY` is absent or a plain field of the records walked to that is the edge's declared natural order (the edge is described and leads to one type of record) on a field declared a number that is never absent. The records answered do not change; a failure on a page the engine no longer asks for no longer fails the run. A recorded walk's trace entry (`block`) gains `pages`, the pages it read.
