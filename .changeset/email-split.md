---
"@listen-fire/resend": minor
"@listen-fire/mailgun": minor
"@listen-fire/handbook": patch
"@listen-fire/jev": patch
---

Inbound email is one module per provider. `@listen-fire/resend` (`@lf/resend`) receives mail through Resend: it checks the Svix signature on each notification and fetches the message with the connection's API key. `@listen-fire/mailgun` (`@lf/mailgun`) receives the form Mailgun posts and checks its signature. Both give a program the same `Emails` edge, `Email` record and `Attachments` edge `@listen-fire/email` gave, and neither reads the process environment. Released with listen-fire 0.18, which removes `@lf/email`. The handbook and the Jev chapter connect `@lf/resend`.
