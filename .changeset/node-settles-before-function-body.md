---
"@listen-fire/movement-lang": patch
---
A file's own statements are checked in written order, each node settling at its own statement, and every function body after them, so a function written above a node or its connection reads the node's borrowed record field as the record, as one written below it does: a text handed to it is refused with `MOV_GRAPH_FIELD_TYPE`, and reading a member of it checks clean. A function's body may read a connection or a file value written below it. A record held in a field fits one asking for a record whose choice member takes every value its own can be, in any order.
