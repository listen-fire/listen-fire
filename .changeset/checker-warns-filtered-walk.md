---
"@listen-fire/movement-lang": patch
"@listen-fire/engine": patch
"@listen-fire/engine-contracts": patch
"@listen-fire/handbook": patch
"@listen-fire/slack": patch
"@listen-fire/affinity": patch
"@listen-fire/airtable": patch
"@listen-fire/evertrace": patch
---

A walk from a system's root whose filter listen-fire applies itself reads the whole collection on every run. The check warns on one (`MOV_HOP_FILTER_ENGINE`) where the module says the collection holds 10,000 records or more, or does not say how many, for every module, including one that declares no abilities. A module says it with `expectedRecords` on the collection's entry point, and a rough order of magnitude is enough; the catalog snapshot carries it on the collection and stays at contract version 3. Slack states about 1,000 channels and 1,000 users, so a walk over either is not warned. Affinity states 100,000 organizations and 100,000 persons, so a walk over either is. Affinity's opportunities, reminders and list entries, and Airtable's bases and tables, are stated small; an Airtable table's rows state no size. The handbook's traversal chapter says when the check warns.
