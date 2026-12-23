---
"@listen-fire/engine-contracts": patch
---
A write's answer (`createRecord`, `updateRecord`, `deleteRecord`, `linkRecords`, `unlinkRecords`) may carry `warnings`, a list of text; a link or unlink answer keeps it, and one that is not a list of text is refused at the wire.
