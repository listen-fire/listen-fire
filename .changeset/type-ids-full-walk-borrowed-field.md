---
"@listen-fire/movement-lang": patch
---
A field's type can be borrowed off the record a walk lands on, `s: <pipeline-[b:Bases WHERE b.Name == "Ops"]->-[:Deals]->.Amount> = "1"`, on a typed variable and a `type` alias. The walk is the record type's own, checked once where it is written: where it lands nowhere the type is refused with the walk's own words and nothing about the field, and a field the table lacks is `MOV_BORROW_UNKNOWN_FIELD`. A node's field, an extraction field and a type argument still borrow through one plain hop; the parser refuses a walk there.
