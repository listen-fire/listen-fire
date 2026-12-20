---
"@listen-fire/gmail": minor
"@listen-fire/mailgun": minor
"@listen-fire/resend": minor
---

The most characters of text made from an email that has only an HTML body is now the setting `body_text_characters` in Gmail, Mailgun and Resend (1 to 67,108,864, default 16,777,216, as before). Give it at connect with `--setting`. A value that is not a whole number in that range fails by name.

When an email's text is longer than the setting, its `Body` ends with a line that says so and names the setting. The line used to say "it is longer than 16 MiB."; it now says how many characters the text was cut at and which setting sets that.

### Breaking

- A program that matched the old closing line of a cut `Body` (`it is longer than 16 MiB.]`) no longer matches it.
- `emailArrival` (Mailgun and Resend) takes an options object (`{ identityOf, bodyTextCharacters }`) where it took the identity as its second argument. `htmlText` takes `{ cap }` as an optional second argument, and `decodeGmailMessage` takes `{ bodyTextCharacters }`.
- `MailgunInboundSources` and `ResendInboundSources` each gain `bodyTextCharacters()`.
