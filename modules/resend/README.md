# @listen-fire/resend

Inbound email through Resend as a Listen-Fire module (`@lf/resend`, bundled with `listen-fire`). Mail sent to the address you set up at Resend, plus a key after a plus sign (`inbox+deals@yourdomain.example`), runs the listens that name that key. Each message has its sender, subject, body and attachments. [`@lf/mailgun`](../mailgun/README.md) gives the same fields for mail received through Mailgun.

## Setting it up

```
listen-fire connect @lf/resend --webhook-secret <the webhook's whsec_ secret>
listen-fire credential add --module resend mail
```

The credential asks for:

- `apiKey`: a Resend API key. Resend's webhook carries only the message's id, so the module fetches each message and its attachments with this key.
- `baseUrl`: leave it empty for Resend's own API.

In Resend, add a webhook for the `email.received` event. Its address is the one `listen-fire serve` prints for the connection, under `publicUrl` when `lf.yaml` names one. Copy the webhook's signing secret (`whsec_…`) into `--webhook-secret`.

The module checks each notification's Svix signature. It refuses one signed with another secret, or stamped more than five minutes from now. It answers an event that is not mail arriving and runs nothing. The module reads nothing from the process environment.

## What a movement sees

```
inbox = connect `@lf/resend` using mail

function deal(m: <inbox-[:Emails]->>) {
  return "${m.From}: ${m.Subject}"
}

listen to inbox-[e:Emails WHERE e.Key == "deals"]-> fire deal
```

- `Emails` is the edge each message arrives on. A listen names the keys it takes: `e.Key` is the plus suffix of the address, lower case, and `""` for mail sent to the address itself.
- An `Email` has `Message Id`, `Key`, `Subject`, `From`, `To`, `HTML Body`, `Plain Body`, `Body` (plain text, made from the HTML when there is no plain part) and `Forwarded Through` (the inboxes that forwarded it, from its forwarding headers).
- `m-[:Attachments]->` reaches each `Attachment`: `Name`, `Content Type`, `Size` and `File`.

## Known gaps

`listen-fire modules test` reads collections and makes records, and `@lf/resend` has neither: its only edge, `Emails`, is one a program listens to and cannot read. The module test kit does not exercise a module that only listens, so it reports a failure for this module whatever fake it is given. The module is tested by its own tests (`pnpm --filter @listen-fire/resend test`) and by the command test `resend.test.ts` and `email_removed.test.ts` in `apps/cli/src/__test__/`.
