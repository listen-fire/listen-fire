---
"@listen-fire/movement-lang": minor
---

A variable declares its type as a parameter does, or borrows a field's by path (`s: <crm-[:Companies]->.Stage> = flag ? "Seed" : "Series A"`); a value that does not fit is `MOV_BINDING_TYPE`, and the name has the declared type. A closure inside an expression declares its return type (`map(xs, (x): <Thesis> => …)`). Written choices fit a typed variable, an argument and a declared return as they fit a field; plain text there is `MOV_ENUM_PLAIN_TEXT` or `MOV_DATE_PLAIN_TEXT`. The AST's `assign` statement gains an optional `type`, a type reference an optional `field`, and the expression tree's closure an optional `returns`. See the 0.17 guide, section 15. An option holding a choice the field lacks is refused naming the choice (`MOV_ENUM_UNKNOWN_VALUE`), and a number written into an option is refused (`MOV_WRITE_FIELD_TYPE`).
