---
"@listen-fire/movement-lang": minor
---

The checker refuses plain text written where an option with fixed choices is taken (`MOV_ENUM_PLAIN_TEXT`) or where a date is taken (`MOV_DATE_PLAIN_TEXT`, naming `Date.parse`), from 0.17.0. A written choice, a conditional of written choices, an option whose choices are all among the field's and a written date stay accepted. An unannotated extracted field written into an option is refused at the node (`MOV_EXTRACT_NEEDS_ANNOTATION`). See the 0.17 guide, section 15.
