---
"@listen-fire/movement-lang": minor
---

The checker refuses a field read off a date, a date and time or a file, or off a list of them (`MOV_VALUE_HAS_NO_FIELDS`), from 0.17.0: `d.Year` with `d` a date checked clean and was untyped. A field read off a list of lists of text or numbers, or off text held in a record's or a map's member, is refused as one off text is (`MOV_TEXT_HAS_NO_FIELDS`). A field read across records and one off a JSON value stay accepted. See the 0.17 guide, section 16.
