---
"@listen-fire/resend": minor
"@listen-fire/webhook": minor
---

A Svix signed delivery to Resend, and a Stripe style signed delivery to the webhook module, were refused when their signed time was more than 5 minutes from the module's clock, with no way to change the 5 minutes. Both now take the setting `signature_max_age_seconds` (default 300, a whole number of at least 1), the one Mailgun already has. Give it at connect with `--setting`. A value that is not a whole number of at least 1 fails the check naming the setting.
