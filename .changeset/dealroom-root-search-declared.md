---
"@listen-fire/dealroom": patch
---

Dealroom's Companies, Investors and People collections declare that Dealroom searches them, as Funding Rounds already did. `listen-fire` reads a collection's abilities from the module's entry point, and those three entry points said nothing, so it took a `WHERE`, an `ORDER BY` and a `LIMIT` over them as its own work, and the check warned that every run reads the whole collection. They now reach Dealroom's search, as the module's description of them says.
