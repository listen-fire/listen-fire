---
"@listen-fire/airtable": patch
---

A list field made after the module last read a table's fields (a new multiple select, link or attachment field) arrives as an empty list, not absent, on a row that holds any cell the kept fields cannot name, on a row of a table they lack, and on a delivery whose cells name a field they lack: the module reads the base's tables again first. A program checked in 0.17 cannot test a list field for absence, so it relied on this. A new list field that is empty on every row answered leaves no trace, and stays absent until the kept fields are read again (at most ten minutes later; a minute for a delivery).
