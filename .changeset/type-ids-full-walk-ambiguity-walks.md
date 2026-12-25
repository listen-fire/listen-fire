---
"@listen-fire/movement-lang": patch
---
`MOV_TYPE_NAME_AMBIGUOUS` prints the walk to each type a name could mean (`<pipeline-[b:Bases WHERE b.Name == "Ops"]->-[:Deals]->>`), built from a new optional `member` field on a catalog position (`{ of, field, value }`: the type the position is a member of, and the field and value its label is read from). A catalog without it gets the refusal by the edges that reach each type and its fields, as before.
