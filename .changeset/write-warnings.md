---
"@listen-fire/engine-contracts": patch
---
A write's answer (`createRecord`, `updateRecord`, `deleteRecord`, `linkRecords`, `unlinkRecords`) may carry `warnings`, a list of text; a link or unlink answer keeps it. A `warnings` that is not a list of text never fails a write that landed: the wire lets it through and the engine traces one warning saying it could not be read.
