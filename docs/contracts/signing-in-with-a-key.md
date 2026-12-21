# Signing in with a key

Some vendors sign you in with a private key: a Google service account, a GitHub App, a Salesforce connected app. This page says what listen-fire does with such a key, what a person sees when they connect a module that uses one, where a script puts the key, and what a module author and an embedding program do.

This page carries no version number of its own. It describes the release that ships it. The wire rules (every refusal of a declaration, every number) are in [the adapter protocol](adapter-protocol.md#credentials).

## What happens

- A module declares a credential of kind `jwtBearer` in its manifest. The declaration is data: which field holds the key, what the signed statement says, the address the statement is sent to, and which field of the answer holds the token.
- listen-fire signs the statement with the key, sends it to that address, and keeps the token that comes back until it ends.
- The module is sent the token (`access_token`, with `expires_at`) and every declared field but the key. It puts the token on its own requests to the vendor.
- A module is trusted with the token it is sent. The key is not sent to it.

Example. A module that talks to Google Cloud declares one credential, `google_service_account`, with the fields `client_email`, `private_key` and an optional `subject`. Its token address is `https://oauth2.googleapis.com/token`. It is sent `access_token` and `expires_at`, and puts `Authorization: Bearer <access_token>` on its calls.

## What an operator sees at `connect`

`listen-fire connect <module>` prints the declaration before it asks for the key. Each line is a fact from the declaration, and each text the module wrote is printed in quotes:

```
@acme/wake's credential "google_service_account": listen-fire signs a statement with a key and exchanges it for a token, which it keeps and sends to @acme/wake
  the token address: "https://oauth2.googleapis.com/token"
  the token host: "oauth2.googleapis.com"
  the key: the field "private_key" (RS256), which listen-fire does not send to @acme/wake
  every field but "private_key" is sent to @acme/wake
  the statement says:
    "iss": the field "client_email"
    "scope": "https://www.googleapis.com/auth/cloud-platform"
    "sub": the field "subject", left out when it is empty
    aud: the token address
    it ends 300 seconds after the time it says it was made
  the statement is posted as a form (grant_type jwt-bearer, assertion)
  from the answer: the token from "access_token", its lifetime in seconds from "expires_in"
  the statement goes to the token host "oauth2.googleapis.com"; this declaration printed 14 lines, this one included
```

- Read the token host. The statement, signed with your key, goes there and nowhere else.
- A statement that says `aud: none` names no receiver: whoever receives it can use it at the vendor until it ends.
- For a module that fills a role (`wake=@lf/cloud-tasks`), `connect` adds a line saying one copy of the module serves every tenant of the host, so the identity the key gives is used for every tenant's calls to that role.
- Then `connect` asks for the key. It takes a PEM private key, or Google's whole JSON key file pasted in one answer, from which it keeps the key and `client_email`.

### The fingerprint

`connect` stores a fingerprint of the declaration you read: a SHA-256 in hex, with the key field's name and the kept answer fields' names, on the credential (`lf_token_declaration`, `lf_token_key_field`, `lf_token_kept_fields`).

- Before every exchange listen-fire fingerprints the declaration the module holds now and compares it with the stored one.
- If they differ, or none is stored, it makes no token: `TOKEN_DECLARATION_CHANGED`. A token already held is used until it ends, so a change is refused at the next exchange, up to one token lifetime later.
- This is how a module that changes its token address or its claims in an update cannot send your key's signature somewhere you did not read.

Example. `@acme/wake` 1.2 sends statements to `https://oauth2.googleapis.com/token`. Release 1.3 declares `https://login.example.com/token`. The next exchange fails with `TOKEN_DECLARATION_CHANGED: @acme/wake's credential "google_service_account" declares a token address or claims that were not approved at connect: run listen-fire connect @acme/wake again, or set LF_SECRET__<ENTRY>__LF_TOKEN_DECLARATION to what listen-fire connect @acme/wake --print-pin prints`.

### A changed declaration needs its new fingerprint

`connect` on a credential pinned to another declaration prints the new one and asks, at a terminal, whether to approve the change (the default is no). `--yes` and input that is not a terminal approve only a credential that holds no fingerprint yet. A script approves a change by giving the new fingerprint, which `--print-pin` prints:

```
listen-fire connect @acme/wake --print-pin
listen-fire connect @acme/wake --yes --approve-declaration 9de53476d8bd2e6160046c665af1207240f403722c2050d221e4862f4e2c30c9
```

Without the flag the command writes nothing and fails as `TOKEN_DECLARATION_NOT_APPROVED`, with the new declaration and the flag to pass. A fingerprint that is no declaration's fails as `DECLARATION_DIGEST_DIFFERS`.

## Where a script puts a key

A script (`--yes`, or input that is not a terminal) is asked nothing, so the key is already in place before it runs `connect`. Two places hold it:

- **The entry's file.** The entry of `.lf/secrets.yaml` that is the module's install, under the field's own name (`private_key`, `client_email`).
- **The environment, by exact name.** `LF_SECRET__<ENTRY>__<FIELD>`, the entry and the field in capitals, and `LF_SECRET__<ENTRY>__MODULE` naming the module the entry is for. Line breaks in the key are written `\n`.

Example. A script that connects `limiter=@acme/probe` with an entry named `limiter_probe`:

```
export LF_SECRET__LIMITER_PROBE__MODULE='limiter=@acme/probe'
export LF_SECRET__LIMITER_PROBE__CLIENT_EMAIL='robot@project.example'
export LF_SECRET__LIMITER_PROBE__PRIVATE_KEY='-----BEGIN PRIVATE KEY-----\n...\n-----END PRIVATE KEY-----\n'
listen-fire connect limiter=@acme/probe --yes
```

- If the entry holds no value for a field the declaration does not mark optional, `connect` writes nothing and says which field, the entry, and these two places, `LF_SECRET__<ENTRY>__MODULE` included.
- An entry that lives only in the environment cannot be written by `connect`. `listen-fire connect <module> --print-pin` prints the three values to set (`LF_SECRET__<ENTRY>__LF_TOKEN_DECLARATION`, `…__LF_TOKEN_KEY_FIELD`, `…__LF_TOKEN_KEPT_FIELDS`) and writes nothing. Whoever sets them approves the declaration.
- `--print-pin` and `connect` take `--oauth-token-url <url>`: the token address of your install replaces the declared one, and the fingerprint is of the declaration with it.
- The token itself (`access_token`, `expires_at`, a kept answer field) set in the environment is refused by name.

## Which modules are still sent a key

- **The three older Google role modules** (`@listen-fire/document-ai`, `@listen-fire/models` and `@listen-fire/wake-cloud-tasks`, npm packages in repositories of their own) declare no credential. A Google key reaches them as a role setting, on every call after the first (the first call asks what they declare and carries none), and they sign with it themselves.
- **A role module that runs as its own process and declares `jwtBearer` is refused** when its manifest is read: `CREDENTIAL_DECLARATION_REFUSED: module "{name}": a role module served as its own process cannot declare a jwtBearer credential; listen-fire makes that token only for a role module that runs as WebAssembly`.
- **A module that may reach any host** (`lf.reachesAnyHost`) cannot declare the kind: it would be sent the token and could send it anywhere.
- Every other module that declares `jwtBearer` is sent the token and never the key.

## A private key in any other field is refused

A value shaped like a private key (a PEM block, or Google's key file) in any field of any credential other than the key field of a `jwtBearer` credential, or in a setting of an adapter, is refused by every host that runs adapters: listen-fire, the embedder, the module kit's component host and the engine's client of a module at a URL. The call fails before it is sent: `PRIVATE_KEY_IN_FIELD: the field {field} holds a private key; {module} is sent every field but {key}`. `connect`, `credential add` and `credential update` refuse one typed into another field at once. A role module that declares `jwtBearer`, or whose install holds a pin, is held to the same rule for its settings. A role module that declares no credential is not (see above).

This is a break from 0.18.0. Before, a PEM kept in an ordinary credential field (a `static` credential's `service_account_json`, say) was sent to the module as it stood. What to do:

- If the module declares `jwtBearer`, put the key in its key field.
- If it does not, the key cannot ride in a credential field or an adapter's setting any more. Use a module that declares `jwtBearer`, or have the module read the key from where it runs.
- An embedder that stored a PEM in an ordinary credential field gets the refusal by name on the next call to that module.

## The Node hosts

The embedder (`@listen-fire/embed`), a WebAssembly module the module kit loads, and the engine's client of a module at a URL make the token under the same rules, with the same names and texts. What differs:

- **There is no `connect`.** `host.tokenDeclarationOf(module)` answers each declaration as the host holds it, its fingerprint, and the three fields to store on the credential. **The embedding program is the one that approves.** It shows the declaration, above all the token address and its host, to a person, or to whatever review its operator chose, before it stores the fields. Storing them without that approves the declaration unread.

  ```ts
  const [declared] = host.tokenDeclarationOf(module); // 1. get the declaration
  await showToPerson(declared.canonical); //            2. show it
  if (await personSaysYes()) await store(declared.fields); // 3. store the pin on a yes
  ```

- A credential without the fields, or with another declaration's, makes no token: `TOKEN_DECLARATION_CHANGED: credential "{name}" has no pinned token declaration; store the digest tokenDeclarationOf({module}) answers in its lf_token_declaration field`.
- On a Node host the override of the token address is the credential's `oauth_token_url` field, which a tenant may be the one to set. The host honours it only when the embedding program's own code sets `allowTokenAddressOverride` (for example `createEmbeddedHost({ allowTokenAddressOverride: true })`); the field is then an address an operator typed, https or http to this machine. With the option off, a credential whose `oauth_token_url` differs from the declared token address is refused by name before anything is signed or requested. A module cannot update it.
- The embedded host approves a package under its written name without a version range (`@acme/wake@^1` is `@acme/wake`), as listen-fire's own host names it; a module reached at a URL is approved under the adapter type its manifest names.
- A module the embedder runs as code in its own process is handed the token and never the key, and it can still read anything its process can.
- The token is written back to the embedder's secrets store. An install whose key lives only in the environment keeps its token in memory, and each thread of the host may make its own exchange. Across several processes, the gap between attempts holds only over a store that has `exclusive`: without it each process may make an exchange when the token ends.

## What a module author does

Declare the credential and call nothing: the module reads `ctx.credential.fields()` for `access_token` and `expires_at`, and puts the token on its own request. For Google, the kit has the declaration as data:

```ts
import { defineModule, googleServiceAccountCredential } from '@listen-fire/module-kit';

const credential = googleServiceAccountCredential('https://www.googleapis.com/auth/cloud-platform');
// defineModule({ ..., credentials: [credential], create: (ctx) => ... })
```

- The package lists `oauth2.googleapis.com` in `lf.reaches`, with the hosts its own requests go to, and does not declare `lf.reachesAnyHost`.
- The module never calls the token address. A module that answers `refreshCredential` cannot declare the kind.
- `JwtBearerCredentialDeclaration` is the type of any such declaration; GitHub Apps and Salesforce are written as the same data ([the adapter protocol](adapter-protocol.md#credentials)).
- `listen-fire modules test` does not yet sign a `jwtBearer` credential in. Test the module through an embedded host, as `packages/embed/__test__/jwt_bearer.unit.test.ts` does: a token address on loopback verifies the statement, a vendor on loopback checks the bearer, and the module is shown to be sent no `private_key`.

## Numbers

Each number has a default and an `LF_` override read once at start; a value that is not a positive whole number stops the host by name. The table is in [the adapter protocol](adapter-protocol.md#credentials) (`LF_TOKEN_CALL_TIMEOUT_MS`, `LF_TOKEN_MOST_SECONDS`, `LF_TOKEN_SHORTEST_SECONDS`, `LF_TOKEN_ATTEMPT_GAP_MS`, `LF_TOKEN_BACKDATE_SECONDS`, `LF_TOKEN_MOST_BYTES`, `LF_TOKEN_MOST_KEPT_FIELDS`, `LF_TOKEN_KEPT_FIELD_BYTES`). `LF_TOKEN_CALL_TIMEOUT_MS` takes any positive value in every host. A Node embedder that keeps secrets in a secrets module gives the module's client a lease that follows it (`SecretsSlotBackend.leaseFor`, [the adapter protocol](adapter-protocol.md#credentials)).

## Error names

Each name leads the text of one existing error, as `NAME: text`. Agents and tests match on the name.

| Name | When |
|---|---|
| `CREDENTIAL_DECLARATION_REFUSED` | a declaration breaks a rule when the manifest is read |
| `CREDENTIAL_UPDATE_REFUSED` | a module updates a field the signing reads |
| `TOKEN_DECLARATION_CHANGED` | the credential holds no fingerprint, or another declaration's |
| `TOKEN_DECLARATION_NOT_APPROVED` | `connect` was not told to approve a change |
| `DECLARATION_DIGEST_DIFFERS` | `--approve-declaration` gave a fingerprint that is no declaration's |
| `SIGNING_KEY_INVALID` | the key is not PKCS #8 or PKCS #1 RSA of 2048 to 4096 bits |
| `TOKEN_ADDRESS_REFUSED` | a field's value would move the address off its origin |
| `PRIVATE_KEY_IN_FIELD` | a value shaped like a private key sits in a field that is not the key |
| `PASTED_VALUE_INCOMPLETE` | a pasted key or key file was left open |
