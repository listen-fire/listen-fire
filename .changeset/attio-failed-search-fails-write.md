---
"@listen-fire/attio": minor
---

A write with a `unique by` first searches Attio for a record that already fits. When that search failed (Attio down, a refused filter, or the object's attributes not readable), the module wrote a line to its log and created a new record, so a person or company already in Attio could be made a second time. The write now fails as not applied, saying the search failed and what Attio said; nothing is written.

A list whose attributes cannot be read, or a workspace whose lists cannot be read, used to be left out of the types a program sees, so the program's check said the list was unknown. The read now fails, saying why and naming the setting when it is `attribute_pages`.

### Breaking

- A write whose search for a match fails now fails, where it created a record.
- A program that names a list fails its check with the reason when Attio cannot answer for the list, where the list was called unknown.
- When Attio cannot list the workspace's lists, every read that needs the catalog fails, naming the reason, until it can.
