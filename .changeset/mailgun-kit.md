---
"@listen-fire/mailgun": patch
---

`listen-fire modules test modules/mailgun` ends with no failures. The module's fake (`__test__/serve_fake.cjs`) serves Mailgun's stored attachment path and makes the kit's deliveries: a store route post signed at that moment, with one attachment linked on the address the module is lent, and the same post signed with another key, which the module refuses.

An attachment's download is sent again after a slow down, a server error or a lost answer, by the module kit's rule for a read. A download Mailgun answers with 401 fails as a refused credential, which names the connection: `mailgun: the download of the attachment at <host and path> was refused (401): Mailgun refused the API key; update the credential's apiKey.` Before, it failed with the status alone.
