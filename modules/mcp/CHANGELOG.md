# @listen-fire/mcp

## 0.13.1

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.13.0

### Minor Changes

- e04e821: A call to an MCP tool that changes things now says whether it may have been applied: after a 5xx, a cut or dropped connection, a wait that ran out or an answer that is too large or not JSON, the run records "may have applied" and `listen-fire runs rerun` refuses it unless forced (before, it failed as a plain error and a rerun sent the call again). A call is compared with the tool as the server lists it at that moment and fails by name, before anything is sent, if the tool is gone, a required argument is not sent, or an argument is no longer the tool's. A tool with an empty name, a control character in its name or a name over 128 characters is left out of the catalog with a warning, and two tools of one name fail the listing. Errors name the server by its origin, never the whole `url`. Two new settings bound the memory a tool list can use: `listing_bytes` (16 MiB, the pages of one listing together) and `listing_cache_bytes` (32 MiB, the listings kept between calls). A connected server is trusted: the README says that its `readOnlyHint` decides which tools may be sent again and that a tool's answer reaches the program as the server gave it.
- ba76b8b: The MCP module runs as a WebAssembly component (`dist/mcp.wasm`), so `listen-fire connect @lf/mcp` installs it as one and no Node process runs beside it. It reaches one address: the origin (scheme, host and port) of the `url` in the credential, and nothing else. The credential's `url` field keeps its name. The host's `fetch` answers once a whole body is in (or its first megabyte), so a server that keeps its event stream open after the result holds the call until the `request_timeout_ms` limit (60 seconds by default); the call then fails with `the server did not answer tools/call within 60000 ms; a server that answers with an event stream must end the stream after the result (raise the setting request_timeout_ms)`. The client does not resume streams, answer a request from the server, speak the older HTTP and server sent events transport, or find OAuth endpoints from the server; a server that needs one fails by name.
- afeaad4: Breaking: the form of a created record's id changed. A tool call used to give its record a new random id each time (`create_issue:<uuid>`); the id is now the tool's name and a short digest of what the server answered (`create_issue:3f2a9c0d41b7e865`), so a call made again with the same answer reads as the same record. A program that kept an old id will not match a new one.
  
  The id names the answer, not the created thing: a tool that answers the same words every time (such as "Done.") gives every call of that tool the same id.
- 7eadfc7: Six numbers of a connection to an MCP server are now settings, with today's number as the default: `request_timeout_ms` (60000), `answer_bytes` (4 MiB), `event_bytes` (4 MiB), `redirects` (5), `tool_pages` (100) and `tools_listed` (10000). A call that passes one fails naming the setting that raises it, and a request redirected more often than `redirects` now fails saying so. Give them at connect with `--setting`.

### Patch Changes

- 1d32c8e: The MCP module reaches only the server in its credential's `url` field, on that address's own scheme, host and port: the package names `url` as its address field (`lf.addressField`) and no longer declares `lf.reachesAnyHost`.
- d4f7570: The MCP module reads a server's answer the way a WebAssembly component's fetch gives it, so the same client runs in a component. A request from the server (other than a ping) now fails the call at once, naming what the server asked for and that this module does not speak it; before, the client read past it, and a server that waited for the answer held the call until the time limit. An answer the server breaks off now says which answer broke off, where it said only "terminated". One event of an event stream is bounded on its own (by default 4 MiB, the bound on a whole answer).
- d889c84: The MCP module no longer uses the vendor SDK: it speaks the streamable HTTP transport itself (initialize, tools/list, tools/call, over the fetch the host gives it), so it carries no dependency and no `node:crypto` import. A program and a connection read the same. A server's answer is now bounded: an answer over 4 MiB, or a request not answered within the time limit (60 seconds by default), fails with an error that says which, and a server's malformed answer fails with a plain description of what it sent. An error from the server reads as "HTTP 500 from the server: …" where the SDK wrote "Streamable HTTP error: Error POSTing to endpoint: …". An event with no data (a priming or keep alive event) and an event that is not JSON are skipped while the client waits for the answer. A server's tool list is read to at most 100 pages and 10,000 tools, and a page cursor it repeats fails the listing. A tool call answer whose `content` is not a list of parts, or whose `isError` is not true or false, fails with a plain description. The client does not follow a redirect from http to https (the SDK did), and an answer with another id, or a null id, fails at once (the SDK waited for the time limit).
- 47a7854: A call to an MCP tool that changes things is no longer sent again after a `503` that asks for a wait (`Retry-After`): a gateway may have passed the call on before it answered, so the run now fails saying the write may have been applied. Such a call is sent again only after a `429` or a connection that was never made. Once any attempt may have reached the server, the call is reported as may have been applied, whatever a later attempt met. A `301`, `302` or `303` that was not followed is now may have been applied (the server may have handled the call before it redirected); a `307` or `308` stays not applied. A read whose request the host ended before it was sent no longer fails as a write, so `listen-fire runs rerun` no longer refuses its run. An error names only the origin of a redirect it did not follow, and the credential url's path and query are cut out of a server's answer that repeats them. A write whose credential cannot be used is reported as not applied.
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
- Updated dependencies [a8f72ad]
- Updated dependencies [3486df5]
- Updated dependencies [dcfea4c]
- Updated dependencies [da15b56]
- Updated dependencies [338280c]
- Updated dependencies [f620748]
- Updated dependencies [5f367c4]
  - @listen-fire/module-kit@0.17.0

## 0.12.15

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

## 0.12.14

### Patch Changes

- 134ef2f: The core peer floor is now `>=0.13.1`. The handbook section's examples connects a module with no import, which 0.13.0 does not read, so a 0.13.0 host installed it cleanly and then failed on its examples.

## 0.12.13

### Patch Changes

- 83543ba: `connect` names the adapter and the credential itself (``gh = connect `@lf/github` using my_github``, `crm = connect #acme_crm using acme` for a module that is no package), with no `import … from adapters` or `from credentials`; the import form is deprecated and still checks under a `0.13` pin. The wasm checks the new form; the handbook, the modules' examples and the authoring MCP's guidance show only it, and the handbook's programs listen to the `manual` and `cron` units by name rather than connecting them.
  
  `@listen-fire/embed`: a module the host registers from a package (`modules: [{ module: slackModule, package: "@lf/slack" }]`) is connected by that package's name, as on every host; the host's own modules are connected as `#` and their adapter type.
- Updated dependencies [4516899]
- Updated dependencies [4bb86df]
- Updated dependencies [c7004f6]
  - @listen-fire/module-kit@0.14.0

## 0.12.12

### Patch Changes

- fd83888: The module's description and README show a listen as a traversal (`listen to crm-[:Company]-> fire triage`), the 0.13 form; the retired `listen to crm { events: [...] }` is gone from them.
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

## 0.12.11

### Patch Changes

- The command is now `listen-fire`, no longer `lf`: every message, hint, description and handbook page that tells someone what to run names `listen-fire` (for example `listen-fire connect s3_files`, `listen-fire credential add --module webhook <name>`). Module names (`@lf/…`), `lf.yaml`, `.lf/` and `LF_*` variables are unchanged.
- 93e4f6f: `retryingFetch` no longer retries a request the host refused by policy: an error carrying the code `LF_POLICY_REFUSAL` (`POLICY_REFUSAL_CODE`, `isPolicyRefusal`) is thrown at once with its own message, not retried as a network error. `@lf/mcp` benefits through its wrapped fetch.

## 0.12.10

### Patch Changes

- 7eb4ba0: An MCP connection retries a request to its server that failed with a 429, a 5xx or a network error, with exponential backoff and jitter, honouring `Retry-After` and holding the connection on every instance. A call to a tool that changes things is sent again only when the server asked for the wait or was never reached; read-only tools, `initialize` and `tools/list` are retried freely. Four attempts and 20 seconds at most.

## 0.12.9

### Patch Changes

- 2a5e666: A read-only tool's required arguments are marked `pinned`, so `lf check` refuses a read that does not pin one in its `WHERE` with `==` (`MOV_HOP_PIN_REQUIRED`, naming the argument) instead of the run failing. The run still names a required argument that reaches the server without a value.

## 0.12.8

### Patch Changes

- a5f0479: A new module, `@lf/mcp`: any remote MCP server over streamable HTTP. Each connection names its server (`url`) and signs in with a token (`mcp_token`, as a bearer or under a header it names) or OAuth (`mcp`, with the install's endpoints and app). Its tools, read when the connection is described, become types: a tool that changes things is written, and its answer read off the handle; a read-only tool is read from the connection's root with its arguments pinned by the hop's `WHERE`. A refused call fails the run with the server's text. This is the package's first release: `changeset version` takes it from 0.12.7 to 0.12.8.
