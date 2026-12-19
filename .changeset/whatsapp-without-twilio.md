---
"@listen-fire/whatsapp": minor
---

WhatsApp through Twilio is removed. The module now reaches WhatsApp one way, through Meta's Cloud API.

### Breaking

- A WhatsApp connection that went through Twilio stops working. To keep WhatsApp, connect `@lf/whatsapp` again with a Meta access token and the id of the phone number it sends from.
- A credential that still holds a Twilio account (the field `twilioAccountSid`, when it is not empty) is refused when it is first used. The error names the field, never its value, and says to connect with a Meta access token and phone number id. A field that is present but empty is ignored.
- The module no longer reads a Twilio webhook (`From`, `Body`, `MessageSid`, `NumMedia`) or a Twilio media address, and it no longer has the `TWILIO` trigger kind. `lf.reaches` no longer names `api.twilio.com`.
- Through Twilio the credential held an account id and no auth token, so the module could not read media sent through it, and never could.
