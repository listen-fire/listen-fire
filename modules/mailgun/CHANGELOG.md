# @listen-fire/mailgun

## 0.18.0

### Minor Changes

- 18d53e8: Inbound email is one module per provider. `@listen-fire/resend` (`@lf/resend`) receives mail through Resend: it checks the Svix signature on each notification and fetches the message with the connection's API key. `@listen-fire/mailgun` (`@lf/mailgun`) receives the form Mailgun posts and checks its signature. Both give a program the same `Emails` edge, `Email` record and `Attachments` edge `@listen-fire/email` gave, and neither reads the process environment. Released with listen-fire 0.18, which removes `@lf/email`. The handbook and the Jev chapter connect `@lf/resend`. This is the first release of `@listen-fire/resend` and `@listen-fire/mailgun`: `changeset version` takes each from 0.17.0 to 0.18.0.

### Patch Changes

- Updated dependencies [a8f72ad]
- Updated dependencies [3486df5]
- Updated dependencies [dcfea4c]
- Updated dependencies [da15b56]
- Updated dependencies [338280c]
- Updated dependencies [f620748]
- Updated dependencies [5f367c4]
  - @listen-fire/module-kit@0.17.0
