---
"@listen-fire/module-runtime": patch
---

`secrets/oauth2` exports `CLIENT_ID_FIELD` and `CLIENT_SECRET_FIELD`, the credential fields `clientFromFields` reads the app from, so a host can name them.
