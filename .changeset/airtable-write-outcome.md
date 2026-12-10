---
"@listen-fire/airtable": patch
"@listen-fire/module-kit": patch
---

When Airtable answers a create, an update or a delete with a server error, the run says the write may have been applied, and `listen-fire runs rerun` refuses it unless you add `--force`. Run as a WebAssembly component, the run used to fail with `not an object` and did not say whether the record was made; run from Node it already said so. Airtable has no way to make a repeated write safe, so the write is not sent again. A write Airtable turned down (a 4xx such as 422), or one the host refused to send, now says it was not applied, so a rerun is allowed. A write Airtable took but whose answer could not be read says it may have been applied. The fault was in module-kit's shared retry helper: when it read a failed answer in a module built as a WebAssembly component, it failed with a type error. Every module built that way that uses the helper now says the true outcome too.
