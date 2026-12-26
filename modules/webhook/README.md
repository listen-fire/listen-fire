# @listen-fire/webhook

Incoming webhooks from any sender as a Listen-Fire module (`@lf/webhook`). Each connection is one URL; its credential says how deliveries to it are signed. The program declares only what a delivery carries. For Stripe, `@lf/stripe` types its events, objects and amounts for you.

## Setting it up

```
listen-fire add @lf/webhook
listen-fire connect @lf/webhook
listen-fire credential add --module webhook StripeHook
```

The credential asks for:

- `scheme`, one of:
  - `stripe`: the `Stripe-Signature` header (`t=…,v1=…`), an HMAC-SHA256 of `<t>.<body>`. A signature older than `signature_max_age_seconds` (default 300, a whole number of at least 1) is refused: `listen-fire connect @lf/webhook --setting signature_max_age_seconds=3600`. A value that is not a whole number of at least 1 fails the check by name; it is not replaced by the default. The other schemes carry no time and ignore it.
  - `hmac-sha256`: the HMAC-SHA256 of the exact body, in a header the credential names.
  - `none`: unsigned. Any POST runs. This is a choice written down, never a default.
- `secret`: the signing secret (for Stripe, the endpoint's `whsec_…`). Empty for `none`.
- `header` and `encoding` (`hex` or `base64`, default `hex`): for `hmac-sha256` only.
- `idField` (optional): a top-level body field holding the sender's id for a delivery, for `hmac-sha256` and `none`. A retry of a delivery with the same id runs once: the repeat is answered 202 with `duplicate: true` and no runs, and runs nothing. Without `idField` nothing is deduplicated. `stripe` always uses the body's `id` (the Stripe event id).

`listen-fire serve` prints each connection's URL when it starts: `/hooks/webhook/<credential>`, under `publicUrl` when `lf.yaml` names one. Give that URL to the sender.

## What a movement sees

```
stripe = connect `@lf/webhook` using StripeHook
crm = connect #acme_crm using acme

node Payment {
  id: <text>
  amount: <number>
}

function `Payment Failed`(e: <Payment>) {
  write crm-[:Company]-> { Name: "${e.id} failed: ${e.amount}" }
}

listen to stripe-[:Requests]-><Payment> fire `Payment Failed`
```

- The node after `-[:Requests]->` is required. It names a node the program declares, and each delivery is that node.
- `listen-fire check` refuses a read of a field the node does not declare. It also checks the movement's parameter against the node.
- The node's fields are the body's top-level JSON keys.

## What a sender gets back

| Delivery | Answer |
|---|---|
| signed, and it fits a listen's payload | 202, its runs |
| unsigned, mis-signed or stale | 401, nothing runs |
| not a JSON object | 400 `body_not_object` |
| fits no listen's payload (a required field missing or null, or a value of another kind) | 202, nothing runs, as for a delivery no listen is written for; `listen-fire` prints the fields |

## Testing the module

`listen-fire modules test .`, run in this folder, runs the module against a fake sender in `__test__/serve_fake.cjs`. The fake reaches no vendor. It makes two deliveries when the kit asks, both signed with `hmac-sha256` as the kit's own connection says: one signed with the connection's secret, which the program `kit-writes/accept_payment.mvt` takes and checks the fields of, and one signed with another secret, which the kit expects the door to refuse with `signature_invalid`. The fake covers `hmac-sha256`. The `stripe` and `none` schemes are covered by the module's own tests (`pnpm --filter @listen-fire/webhook test`).
