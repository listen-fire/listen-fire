---
"@listen-fire/movement-lang": patch
---
The checker turns a record type's name, as a program writes it, into the type's key in one function: the name one type shows stands for that type, a name none shows is the unknown type it was, and a name two types of one connection show is refused with the new diagnostic `MOV_TYPE_NAME_AMBIGUOUS`, which tells the types apart by the edges that reach each and their fields, in names only. A type is written only by the name it shows, never by its key. A write's explicit type is read among the types its edge lands on first. What the checker shows or offers to write (a fix, an "it has" list, a hint, a borrow) names a type by the name it shows, and a fix is offered only where that name stands for the one type.
