# @listen-fire/webhook

## 0.14.1

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.14.0

### Minor Changes

- 6e95d08: A Svix signed delivery to Resend, and a Stripe style signed delivery to the webhook module, were refused when their signed time was more than 5 minutes from the module's clock, with no way to change the 5 minutes. Both now take the setting `signature_max_age_seconds` (default 300, a whole number of at least 1), the one Mailgun already has. Give it at connect with `--setting`. A value that is not a whole number of at least 1 fails the check naming the setting.

### Patch Changes

- 6bbb32f: `listen-fire modules test` now runs this module: it declares a fake sender, a delivery it takes and one it must refuse (a bad signature). The manifest now states `introspectedSchema`, which says the module's types need a connection's credential to describe, so `listen-fire modules show` no longer tries to describe it alone. Nothing the module does at run time changes.
- Updated dependencies [6b52705]
- Updated dependencies [15e4f77]
- Updated dependencies [b5ab3de]
- Updated dependencies [ea5c7cc]
- Updated dependencies [9fd77df]
- Updated dependencies [285d77f]
- Updated dependencies [1e579b2]
- Updated dependencies [ea63f98]
- Updated dependencies [f91b3b3]
- Updated dependencies [00369b7]
- Updated dependencies [5c8bef7]
- Updated dependencies [12d310e]
- Updated dependencies [bdf5112]
- Updated dependencies [4f0cd51]
- Updated dependencies [3a51c8b]
- Updated dependencies [585ff7e]
- Updated dependencies [86c3563]
  - @listen-fire/module-kit@0.18.0
- da15b56: A module that checks its own inbound requests can run as a WebAssembly module: `inboundRequest(input).bytes` is now a `Uint8Array` where it was a `Buffer`, and the request is read with no Node type. A `Buffer` method on `request.bytes` (`toString('hex')`, `equals`) no longer type checks: wrap it with `Buffer.from(request.bytes)`, or use the kit's `toHex` and `sameBytes`. The kit reads a body the same bytes as Node 24 does for the tested texts, including those with characters above U+00FF and lone surrogates. The webhook module takes the bytes as a `Uint8Array`.
- 2992547: listen-fire now runs the webhook module inside itself as a WebAssembly module, so a project that connects `@lf/webhook` no longer needs Node to run it. Your programs listen exactly as before. Unless your credential says none, a delivery is accepted only when its signature matches the one your credential names (Stripe's, or an HMAC-SHA256 in hex or base64 in the header you chose), and one that does not match, or has no signature, is refused with a 401.
- Updated dependencies [a8f72ad]
- Updated dependencies [3486df5]
- Updated dependencies [dcfea4c]
- Updated dependencies [da15b56]
- Updated dependencies [338280c]
- Updated dependencies [f620748]
- Updated dependencies [5f367c4]
  - @listen-fire/module-kit@0.17.0

## 0.13.4

### Patch Changes

- ab76c34: Needs Node 24.20 or later: `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`). The toolchain and its tests run on Node 24 only (the core's CHANGELOG, under its next patch).
- Updated dependencies [b31f04c]
- Updated dependencies [2e401e5]
- Updated dependencies [dd1d98e]
- Updated dependencies [9293add]
- Updated dependencies [626f59e]
- Updated dependencies [e228da3]
- Updated dependencies [b1784b5]
- Updated dependencies [ab76c34]
- Updated dependencies [ab76c34]
- Updated dependencies [72e3623]
  - @listen-fire/module-kit@0.16.0

## 0.13.3

### Patch Changes

- 134ef2f: The core peer floor is now `>=0.13.1`. The handbook section's examples connects a module with no import, which 0.13.0 does not read, so a 0.13.0 host installed it cleanly and then failed on its examples.

## 0.13.2

### Patch Changes

- 6040ec1: The handbook section keeps the handbook's prose rules: no `for each` or "ask" in prose. The WhatsApp button example connects with `using`, a credential, so it checks.

## 0.13.1

### Patch Changes

- 83543ba: `connect` names the adapter and the credential itself (``gh = connect `@lf/github` using my_github``, `crm = connect #acme_crm using acme` for a module that is no package), with no `import … from adapters` or `from credentials`; the import form is deprecated and still checks under a `0.13` pin. The wasm checks the new form; the handbook, the modules' examples and the authoring MCP's guidance show only it, and the handbook's programs listen to the `manual` and `cron` units by name rather than connecting them.
  
  `@listen-fire/embed`: a module the host registers from a package (`modules: [{ module: slackModule, package: "@lf/slack" }]`) is connected by that package's name, as on every host; the host's own modules are connected as `#` and their adapter type.
- 39c037e: A delivery's acknowledgement counts what it brought again: `eventsProcessed` is the arrivals (and any events) the delivery reported, where since 0.13 it was always 0, as modules report arrivals. `@lf/webhook` declares `inbound.redactFields`, so a kept delivery's request drops the query parameters and top-level body fields a sender that cannot sign puts a credential in: `token`, `access_token`, `api_key`, `apikey`, `api_token`, `secret`, `client_secret`, `password`, `signature`. The run still reads the body as it was sent.
- Updated dependencies [4516899]
- Updated dependencies [4bb86df]
- Updated dependencies [c7004f6]
  - @listen-fire/module-kit@0.14.0

## 0.13.0

### Minor Changes

- acec0bd: A replayed request (`listen-fire listens replay`) reaches a module that checks its own requests with `replayed: true` (adapter protocol 2.6), read by module-kit's `inboundRequest` from the host's call alone, never from a header, the query or the body. `@lf/stripe`, `@lf/webhook`, `@lf/whatsapp` and `@lf/email` skip their signature and timestamp checks for it. A kept request holds only the headers a module names in `inbound.captureHeaders`, never a signature: `@lf/email` names `svix-id` (which tells a Resend notification from a Mailgun post), `@lf/forms` names `content-type`; the others need none (docs/contracts/adapter-protocol.md).
- 1e85960: Each delivery arrives on the connection's `Requests` edge, its body untyped JSON, and the listen states the node it is: `listen to stripe-[:Requests]-><Payment> fire f`. The module declares how a 0.12 `listen to stripe { payload: <Payment> }` becomes it (`listenSettingsBecome`), and no longer declares `listenConfig`, a `fires` edge or event types. A delivery the sender names by an id (Stripe's `id`, the credential's `idField`) is that arrival's identity; one it names by nothing is its own. Adapter protocol 2.6.

### Patch Changes

- Updated dependencies [4c09d6a]
- Updated dependencies [faa7050]
- Updated dependencies [acec0bd]
- Updated dependencies [301dab3]
- Updated dependencies [3c2774e]
- Updated dependencies [dd81bed]
- Updated dependencies [c4af6cc]
- Updated dependencies [a942076]
- Updated dependencies [46efd84]
- Updated dependencies [9520af9]
- Updated dependencies [9e9316c]
- Updated dependencies [5bfc3f2]
- Updated dependencies [66d32d5]
- Updated dependencies [16e3776]
- Updated dependencies [16e3776]
- Updated dependencies [da1a05b]
- Updated dependencies [abc777e]
- Updated dependencies [ad23b9c]
  - @listen-fire/module-kit@0.13.0

## 0.12.9

### Patch Changes

- The command is now `listen-fire`, no longer `lf`: every message, hint, description and handbook page that tells someone what to run names `listen-fire` (for example `listen-fire connect s3_files`, `listen-fire credential add --module webhook <name>`). Module names (`@lf/…`), `lf.yaml`, `.lf/` and `LF_*` variables are unchanged.
- d0a1d12: Stripe's webhook signature check moves into module-kit (`verifyStripeSignature`, `stripeSignature`), so every module that takes Stripe's deliveries checks them one way. `@lf/webhook`'s `stripe` scheme now calls it and behaves as before: the `Stripe-Signature` header's `v1` HMAC of `<t>.<body>`, any of several `v1`s, and a signature older than five minutes refused.
  
  `@lf/webhook`'s handbook section and README point a Stripe sender to `@lf/stripe`, which types its events, objects and amounts.

## 0.12.8

### Patch Changes

- a6b6686: A new module, `@lf/webhook`: incoming webhooks from any sender. Each connection is one URL at `lf serve`'s hooks door (`/hooks/webhook/<credential>`, printed when `lf serve` starts). Its credential (`lf credential add --module webhook <name>`) says how deliveries are signed: `stripe` (the `Stripe-Signature` header, refused when older than five minutes), `hmac-sha256` (a header it names, hex or base64), or `none` (unsigned, written down, never a default). An unsigned, mis-signed or stale delivery is answered 401 and runs nothing; a body that is not a JSON object is answered 400. The listen declares what a delivery carries: `listen to stripe { payload: <Payment> } fire …`. A retried delivery runs once: `stripe` deduplicates on the body's `id`, the other schemes on the credential's optional `idField` (a top-level body field; absent means no dedupe), and the repeat is answered 200 `duplicate: true`. This is the package's first release: `changeset version` takes it from 0.12.7 to 0.12.8.
