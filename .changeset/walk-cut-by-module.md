---
"@listen-fire/engine": minor
"@listen-fire/engine-contracts": minor
"@listen-fire/movement-lang": minor
---

A module that stops a walk at a ceiling of its own can say so. The last page of `iterateRelatedPage` may carry `more: true`, and an edge may declare a `ceiling`, the most records one walk answers (adapter protocol 2.12). A walk a module cut fails with `MOVENG_WALK_CUT` unless its `LIMIT` was reached and the module sorts in the walk's order; one the engine sorts fails, with a sentence added to the text. The same holds for a walk inside an expression and for an `EXISTS` over a module that streams: they now read through the paged call. A module that offers only `getRelated` cannot say it cut, and its walks are not checked.

`listen-fire check` warns of a hop over an edge that declares a `ceiling` with no `LIMIT` within it, or with an `ORDER BY` the module does not apply (`MOV_WALK_CEILING`): "Every run reads at most N records of 'X', the module's own ceiling; with no LIMIT the run fails when there are more." The module applies a walk's order when the `ORDER BY` is the edge's declared natural order, its field and direction, whatever the field's type.

A walk's kept records are one count for the walk statement, across its start records and hops, against `MOVEMENT_MAX_COLLECTION_ITEMS` (1,000,000 by default). The walk fails while it fetches, naming the walk, and not after every record is held.

### Breaking

- From 0.18.0 a walk a module cut at its own ceiling fails with `MOVENG_WALK_CUT` where it used to end short without a word. Why: a program that read the first records of a list as if they were the whole list gave a wrong answer and no sign of it. What to change: add a `LIMIT` with an `ORDER BY` the module applies, narrow the `WHERE`, or raise the module's ceiling setting (Gmail's `search_ceiling`).
- From 0.18.0 a walk inside an expression, and an `EXISTS`, over a module that streams reads through the paged call, so a cut list fails them too. An `EXISTS` stops at the first record that holds and is then true; over a cut list it fails only when no record it read holds: narrow the `WHERE`.
- From 0.18.0 a walk that keeps more than `MOVEMENT_MAX_COLLECTION_ITEMS` records fails while it fetches. What to change: nothing, unless a walk held over a million records; then narrow it.
