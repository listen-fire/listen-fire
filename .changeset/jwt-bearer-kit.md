---
"@listen-fire/module-kit": minor
"@listen-fire/module-runtime": patch
"@listen-fire/embed": patch
---

`googleServiceAccountCredential(scope)` in the module kit gives the declaration of a Google service account as data: the host signs with the account's private key, posts the statement to `https://oauth2.googleapis.com/token` and hands the module `access_token` and `expires_at`, never the key. A package that declares it lists `oauth2.googleapis.com` in `lf.reaches`. `JwtBearerCredentialDeclaration` is the type of any `jwtBearer` declaration.

A private key left in any other field of any credential is now refused by name (`PRIVATE_KEY_IN_FIELD`) when a Node host hands the credential to a module, as listen-fire refuses it. An embedder that keeps a PEM in an ordinary credential field must move it into the key field of a `jwtBearer` credential, or stop keeping it in the credential. A `jwtBearer` declaration whose kept answer fields (`answer.keep`) name a token (`refresh_token`, `id_token`) is refused. The component host refuses a setting shaped like a private key for a module that declares a `jwtBearer` credential.
