---
"@listen-fire/google-drive": minor
---

A program grants a Drive file or folder to its connection by writing it: `write drive-[:Grants]-> { Id: "…" }`. The module asks Google for the id with the connection's token and keeps the item's name and type only if Google answers; a granted folder then reads under `Folders`, a granted file under `Files`, and a granted spreadsheet under `Spreadsheet`. An id that is not letters, digits, `-` and `_` is refused before Google is asked, and an id Google does not answer for is refused by name, with nothing kept. `drive-[:Grants]->` reads every grant, each with its `Id`, `Name` and `Mime Type`.

Under Google's `drive.file` permission a connection sees only the files it created and the ones a person picked for it, so the write grants only an item that Google already shows to the connection. A host that offers Google's picker still grants through it.
