---
"@listen-fire/mailgun": minor
---

The Mailgun module now refuses a post whose signed timestamp is more than 300 seconds from the machine's clock, earlier or later. Before, a post that was captured could be sent again a week later and was accepted again. The refusal is a 406, which Mailgun does not retry, and its text names the age, the limit and the setting to raise. A timestamp that is not a whole number of seconds is refused. A post sent again inside the limit is still accepted, because the module keeps no record of the tokens it has seen. A request that listen-fire kept and plays again is not checked for age.

The limit is the setting `signature_max_age_seconds` (default 300): `listen-fire connect @lf/mailgun --setting signature_max_age_seconds=3600`. A value that is not a whole number of at least 1 fails the check by name.

### Breaking

- A post older than five minutes that was accepted before is now refused. Raise `signature_max_age_seconds` if the machine's clock is behind.
- `MailgunAdapter` takes a second argument, the clock and the limit (`MailgunInboundSources`), and `checkMailgunInbound` takes it as its second argument.
