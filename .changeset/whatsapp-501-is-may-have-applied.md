---
"@listen-fire/whatsapp": patch
---

A WhatsApp message, reaction or typing indicator that fails with an answer that is not a 4xx and not one the module already sends again (a 501, a redirect) now says the write may have been applied, so it is not sent again. Before, it was reported as not applied, which lets the engine send it a second time. A 4xx still says not applied. A media upload is unchanged.
