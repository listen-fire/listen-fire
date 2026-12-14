# @listen-fire/mailgun

Inbound email through Mailgun as a Listen-Fire module (`@lf/mailgun`, bundled with `listen-fire`). Mail sent to the address you set up at Mailgun, plus a key after a plus sign (`inbox+deals@yourdomain.example`), runs the listens that name that key. Each message has its sender, subject, body and attachments, the same fields [`@lf/resend`](../resend/README.md) gives.

## Setting it up

```
listen-fire connect @lf/mailgun --webhook-secret <your HTTP webhook signing key>
listen-fire credential add --module mailgun mail
```

Receiving needs only the webhook signing key, given to `--webhook-secret`. The credential is for attachments, and both its fields may be left empty when the program reads none:

- `apiKey`: a Mailgun API key. Mailgun keeps each attachment behind its API, and the module fetches it with this key.
- `sendingDomain`: the Mailgun domain the mail is received on. The key is sent only to an attachment stored under this domain.

In Mailgun, add a route that forwards the mail to the address `listen-fire serve` prints for the connection, under `publicUrl` when `lf.yaml` names one.

The module checks each post's signature. It refuses a post signed with another key, and one that carries no message. The signing fields never reach a run or a kept request. The module reads nothing from the process environment.

### What the signature covers

- Mailgun signs a timestamp and a token. It does not sign the message.
- The module checks that signature with the webhook signing key.
- The module does not limit how old a signature may be.
- The module does not remember the tokens it has seen.

## What a movement sees

```
inbox = connect `@lf/mailgun`

function deal(m: <inbox-[:Emails]->>) {
  return "${m.From}: ${m.Subject}"
}

listen to inbox-[e:Emails WHERE e.Key == "deals"]-> fire deal
```

The `Emails` edge, the `Email` record and its `Attachments` are the same as `@lf/resend`'s; [its README](../resend/README.md#what-a-movement-sees) lists them.

## Known gaps

`listen-fire modules test` reads collections and makes records, and `@lf/mailgun` has neither: its only edge, `Emails`, is one a program listens to and cannot read. The module test kit does not exercise a module that only listens, so it reports a failure for this module whatever fake it is given. The module is tested by its own tests (`pnpm --filter @listen-fire/mailgun test`) and by the command test `mailgun.test.ts` in `apps/cli/src/__test__/`.
