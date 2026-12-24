# @listen-fire/jev

## 0.12.16

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.12.15

### Patch Changes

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
- 18d53e8: Inbound email is one module per provider. `@listen-fire/resend` (`@lf/resend`) receives mail through Resend: it checks the Svix signature on each notification and fetches the message with the connection's API key. `@listen-fire/mailgun` (`@lf/mailgun`) receives the form Mailgun posts and checks its signature. Both give a program the same `Emails` edge, `Email` record and `Attachments` edge `@listen-fire/email` gave, and neither reads the process environment. Released with listen-fire 0.18, which removes `@lf/email`. The handbook and the Jev chapter connect `@lf/resend`. This is the first release of `@listen-fire/resend` and `@listen-fire/mailgun`: `changeset version` takes each from 0.17.0 to 0.18.0.
- 6d0fee4: listen-fire now runs `jev.score` and `jev.classify` inside itself as a WebAssembly module, so a project that uses `@lf/jev` no longer needs Node to run it. The answers are the same as before.
  
  When Jev is busy, a call is now tried up to four times instead of three, and a server error or an answer lost after the request was sent is sent again too, where before only a rate limit (429) or an overload (529) was. Jev may charge for each try. The cost listen-fire reports for a call is an estimate and counts it once. If Jev says in `Retry-After` how long to wait, the call waits that long; if that would take it past 20 seconds of waiting in all, the call fails at once. Without that header the waits grow from half a second. When the tries are spent the error reads "Jev is overloaded or not answering after 4 tries", followed by the last status Jev sent.
  
  An address the host gives now wins over the `baseUrl` in the credential, which still wins over Jev's own address. A project that sets the address only in the credential works as before.
- Updated dependencies [a8f72ad]
- Updated dependencies [3486df5]
- Updated dependencies [dcfea4c]
- Updated dependencies [da15b56]
- Updated dependencies [338280c]
- Updated dependencies [f620748]
- Updated dependencies [5f367c4]
  - @listen-fire/module-kit@0.17.0

## 0.12.13

### Patch Changes

- ab76c34: Needs Node 24.20 or later: `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`). The toolchain and its tests run on Node 24 only (the core's CHANGELOG, under its next patch).
- 72e3623: The package asks for zod 4.6.7, the version this repository already ran, where it asked for 4.1.12. An installed package no longer pulls in the older zod, and the types it ships (built against 4.6.7) type-check against the zod it installs.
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

## 0.12.12

### Patch Changes

- 134ef2f: The core peer floor is now `>=0.13.1`. The handbook section's examples connects a module with no import, which 0.13.0 does not read, so a 0.13.0 host installed it cleanly and then failed on its examples.

## 0.12.11

### Patch Changes

- 83543ba: `connect` names the adapter and the credential itself (``gh = connect `@lf/github` using my_github``, `crm = connect #acme_crm using acme` for a module that is no package), with no `import … from adapters` or `from credentials`; the import form is deprecated and still checks under a `0.13` pin. The wasm checks the new form; the handbook, the modules' examples and the authoring MCP's guidance show only it, and the handbook's programs listen to the `manual` and `cron` units by name rather than connecting them.
  
  `@listen-fire/embed`: a module the host registers from a package (`modules: [{ module: slackModule, package: "@lf/slack" }]`) is connected by that package's name, as on every host; the host's own modules are connected as `#` and their adapter type.
- Updated dependencies [4516899]
- Updated dependencies [4bb86df]
- Updated dependencies [c7004f6]
  - @listen-fire/module-kit@0.14.0

## 0.12.10

### Patch Changes

- 1e85960: The handbook section's inbox listen is written on the email connection's `Emails` edge (`inbox-[e:Emails WHERE e.Key == "sort-inbound"]->`).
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

## 0.12.8

### Patch Changes

- 6d7a585: A new module, `@lf/jev`: Jev, Typesafe AI's non-generative judge, as two cheap classifier plugins. `jev.score(subject, question)` answers a number from 0 to 1, how likely a statement is true (`if (jev.score(m.Body, "…") >= 0.7)`); `jev.classify(subject, labels, question)` answers `{ label, confidence }`, which of the labels fits. The subject is a text or a record of the fields that matter. Each call answers what it cost (Jev's input tokens at $0.042 a million), counted against the run's cost cap; a request over about 30,000 tokens fails before it is sent; a refused key fails the run naming the credential, and a rate limit or overload is retried three times. The credential is an API key and, optionally, another Jev's address. This is the package's first release: `changeset version` takes it from 0.12.7 to 0.12.8.
