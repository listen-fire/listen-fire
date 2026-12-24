---
"@listen-fire/movement-lang": patch
---
The engine reads a record's stamp through one function: the type keyed by the stamp, else the one type that shows it as its name (for a run parked before 0.18.2 and a module not yet released for it; deprecated, retired under the next compatibility key), else, where two types show it, the run stops and names both. An `IS` test at run compares the written name's type, read as the checker reads it, with the stamp's type.
