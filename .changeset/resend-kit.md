---
"@listen-fire/resend": patch
---

`listen-fire modules test modules/resend` ends with no failures. The module's fake (`__test__/serve_fake.cjs`) is the shared fake services' Resend behind a small front server that makes the kit's deliveries: an `email.received` notification Svix signed at that moment, for an email the fake seeds with one attachment, and the same notification signed ten minutes ago, which the module refuses.

Every request to Resend and to an attachment's download link is sent again after a slow down, a server error or a lost answer, by the module kit's rule for a read: at most 4 tries of a request. The door reads the email before it answers a notification, so a Resend outage now holds the notification up to 20 seconds before the door answers 500 and Resend sends it again. A new optional setting, `read_retry_seconds` (20 by default, a whole number of at least 1), holds the waiting of all the requests one call makes. A request Resend answers with 401 fails as a refused credential, which names the connection: `Resend /emails/receiving/<id> was refused (401): Resend refused the API key; update the credential's apiKey.` Before, it failed with the status alone.
