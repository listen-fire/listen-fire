---
"@listen-fire/movement-lang": patch
---
A type test of a union holds of a record of any member: with `Owner` landing on `Party`, a `Person` or a `Company`, `o is <crm-[:Party]->>` is true of either, where from 0.13.0 to 0.18.1 it was false of every record. A `link` onto an edge that lands on a union joins a record of any member, and a required edge's parent may be a member of a union of unions. The checker warns of each such test for this release (`MOV_IS_UNION_MATCHES`, a new code), naming the union and its members by the names they show.
