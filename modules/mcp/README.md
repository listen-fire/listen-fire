# @listen-fire/mcp

Any remote [MCP](https://modelcontextprotocol.io) server as a Listen-Fire module (`@lf/mcp`). The module is fixed: a connection carries only data, the server's URL and how to sign in. Nothing a connection says starts a process: the module reaches servers over streamable HTTP only.

## How it runs

It is a WebAssembly component (`dist/mcp.wasm`), run by listen-fire itself: no Node process runs beside it, and every request goes through the host's `fetch`.

- **Where it may send requests.** Only the server you give in the credential's `url` field, over that address's own scheme, host and port: the package names `url` as its address field (`lf.addressField`), and `listen-fire add @lf/mcp` and `listen-fire credential add` say so. Any other host is refused with `this module may not reach <host>:<port>`.
- **The credential's `url` field keeps its name.** A connection saved before the module became a component reads as it did.
- **Which addresses the Node host lends.** The command line tool lends the address as typed, over http or https. A program that embeds the Node host lends https on port 443 only, unless it allows others.
- **Limits on what a server sends**, each a setting (below). A server that sends more fails the call, saying which setting it passed.
- **A server must end its answer's stream after the result.** The host hands over an answer once its whole body has arrived (or its first megabyte, if it is longer). A server that sends the result and leaves the stream open leaves the call waiting until the `request_timeout_ms` limit (60 seconds by default), and the call then fails with `the server did not answer tools/call within 60000 ms; a server that answers with an event stream must end the stream after the result (raise the setting request_timeout_ms)`.

## A connected server is trusted

You choose the server, so the module takes its word on two things.

- **Which tools only read.** The server marks a tool `readOnlyHint` when it only reads. The module sends such a call again after a failure, so a server that marks a tool that changes things as read only will see that tool called more than once.
- **What a tool answers.** The answer reaches your program as the server gave it. The module does not check it against the server's `outputSchema`.

## Settings

Set them when connecting the module, one `--setting <name>=<value>` each. A value that is not a whole number in its range fails the call by the setting's name; it is not replaced by the default.

| setting | default | what it bounds |
|---|---|---|
| `request_timeout_ms` | 60000 | how long one request to the server may take (1000 to 3600000) |
| `answer_bytes` | 4194304 | the most bytes of a JSON body, or of a whole event stream (1024 to 268435456) |
| `event_bytes` | 4194304 | the most bytes of one event of an event stream (1024 to 268435456); a value above `answer_bytes` changes nothing, since `answer_bytes` already bounds the whole stream |
| `redirects` | 5 | how many redirects of one request are followed, within the server's own address (0 to 20); the next one fails the call |
| `tool_pages` | 100 | the most pages of tools one listing reads (1 to 10000); more fails the listing |
| `tools_listed` | 10000 | the most tools one server may list (1 to 1000000); more fails the listing |
| `listing_bytes` | 16777216 | the most bytes, as JSON, all the pages of one tool listing may total (1024 to 268435456); more fails the listing |
| `listing_cache_bytes` | 33554432 | the most bytes of tool listings kept between calls, for all servers (1024 to 1073741824); the oldest is forgotten first |

## What a movement sees

Each connection's types are its server's tools, read from the server (`tools/list`) when the connection is described: at `listen-fire check`, and when a run's files are loaded. A changed tool list takes effect at the next describe.

- **A tool whose name cannot be used is left out**, with a warning: an empty name, a name with a control character, or one over 128 characters. Two tools with one name fail the listing, naming it.
- **A call lists the tools again** in its own session, one request for each page of tools up to the page that holds the tool, each counted against the host's request limits, and is sent only if its arguments still match the tool as the server lists it then, by name and by which are required (never by value). A tool that is gone, a required argument the program does not send, or an argument the tool no longer has fails by name before anything is sent, and says to run `listen-fire check` again.

- **A tool that changes things** (anything its server does not mark `readOnlyHint`, or marks `destructiveHint`) is a type a movement writes. Its arguments are the written fields; the call's answer is read off the write's handle.
- **A read-only tool** is a type a movement reads from the connection's root. Its arguments are the `==` tests of the hop's `WHERE`; the call answers one record holding the arguments and the answer.
- Every type has `text` (the answer's text parts, joined by new lines) and `content` (every part, as json). A tool with an `outputSchema` adds `structured` (the whole structured answer) and one field per top-level output property. A result field an argument already names is left out.
- A call the server refuses (`isError`) fails the run with the server's text.

```
crm = connect #acme_crm using acme
tracker = connect `@lf/mcp` using linear

function triage(company: <crm-[:Company]->>) {
  issue = write tracker-[:create_issue]-> { title: "Follow up ${company.Name}", team: "ENG" }
  tracker-[r:search_issues WHERE r.query == company.Name]-> {
    write crm-[:Company]-> { Name: "${r.count} open; ${issue.text}" }
  }
}

listen to crm-[:Company]-> fire triage
```

### Types

A property of a tool's input or output schema is typed as:

| JSON Schema | field |
|---|---|
| `string` | text |
| `string` with `format: date` | date |
| `number`, `integer` | number |
| `boolean` | boolean |
| a `string` `enum` | a choice of those values |
| an `array` of one of the above | a list of it |
| anything else (an object, a union, a mixed list) | json |

A property's `null` alternative (`["string", "null"]`) is dropped. `listen-fire check` refuses a written argument of the wrong type, a value outside an enum, a field the tool does not have, and a `WHERE` comparing an argument to a value of another type. It also refuses a read that does not pin each required argument with `==` (`r.query == company.Name`, to a literal or a name in scope, joined to the rest of the `WHERE` by `AND`), and a read whose `WHERE` calls a function or tests `EXISTS`, since such a `WHERE` is not sent to the server (`MOV_HOP_PIN_REQUIRED`).

## Connecting

Install it once per project, then add one credential per server. `listen-fire connect` asks whether to set up an OAuth app (no by default; `--yes` sets none up), since a token needs none.

```sh
listen-fire add @lf/mcp
listen-fire connect @lf/mcp
listen-fire credential add --module @lf/mcp linear --credential mcp_token
```

- `mcp_token` holds the server `url`, a `token`, and optionally a `header`. Without a header the token is sent as `Authorization: Bearer <token>`; with one, the token is sent under that header as written (`X-Api-Key`). Any number of servers can be connected this way.
- `mcp` is an OAuth sign-in. Its `url` is the server's. The authorization server's endpoints and your app there belong to the install: `listen-fire connect @lf/mcp --oauth-authorize-url <…/authorize> --oauth-token-url <…/token>`, then `listen-fire credential add --module @lf/mcp <name> --credential mcp`. Without an OAuth app, adding an `mcp` credential is refused, naming that command. The sign-in uses PKCE. OAuth therefore reaches one server's authorization server per project.

`listen-fire check` describes each connection the movement files import, once each, as that connection.

## Retries

A request to the server that fails for a reason that may pass is sent again: a `429`, a `5xx` (not `501`), or a network error. Each retry waits longer than the last (about 0.5 s, 1 s, 2 s, each drawn at random below that ceiling, so instances do not retry in step). A `429` or `503` that carries `Retry-After` (seconds or an HTTP date) is waited as long as the server asked, and reported to the host's limiter as a throttle, so the connection is held on every instance, not just in this call. A call makes at most 4 attempts and waits at most 20 s in all; a `Retry-After` longer than what is left fails at once. The error then names the status, the attempts and the wait. Each retry is logged (`@lf/mcp: retrying …`). Retries inside one call do not count again against the run's module call ceiling.

What may be sent again depends on whether the server could already have acted:

| request | retried after |
|---|---|
| `initialize`, `tools/list` | any of the above |
| a call to a read-only tool (`readOnlyHint`, not `destructiveHint`) | any of the above |
| a call to a tool that changes things | a `429`, or a connection that was never made (refused, name not found) |

A call to a tool that changes things that fails says whether it may have been applied:

| what happened | reported as |
|---|---|
| it failed before the call was sent (the credential, `initialize`, the tool list, a tool that changed) | not applied |
| the connection was never made, or the host refused the request before sending it | not applied |
| a `429` that never cleared, a `4xx` other than `408`, or a `307` or `308` that was not followed | not applied |
| JSON-RPC error -32700, -32600, -32601 or -32602 (the server did not run the tool) | not applied |
| a `5xx`, a `408`, any other redirect that was not followed (a `301`, `302` or `303` can come after the server handled the call), or redirects of a `307` or `308` followed past the `redirects` setting | may have been applied |
| the connection was cut or dropped, the wait ran out, or the answer was too large, not JSON or for another request | may have been applied |
| any other JSON-RPC error, such as -32603 | may have been applied |

Once an attempt may have reached the server, the call is not sent again, and it is reported as may have been applied whatever happened next. `listen-fire runs rerun` refuses a run whose write may have been applied unless you force it. A call that the server answers with `isError` is the server's own refusal and is not typed either way.

A tool that changes things is never sent again after a `500`, a `502`, a `503` (with `Retry-After` or without), a timeout, or a connection reset or closed mid-request: the server may have done it, and a second call would do it twice. Any other `4xx` fails at once; a `401` or `403` says the server refused the credential.

A `url` that holds a user name or password (`https://user:pass@host/…`) is refused by the connection, naming the field and the origin only; put a sign in in the token. Every error names the server by its origin (scheme, host and port) only, and names only the origin of a redirect it did not follow, since the path or query of a `url` may hold a key. Where the server's own answer repeats the path, the query or the sign in, they are cut out of the error (a path segment shorter than 8 characters, such as `mcp`, is left).

## Not in this version

A server that needs one of these fails the call, naming what it asked for:

- A request from the server to the client (sampling, elicitation, roots). The client offers none of them, and a call whose server asks fails at once, naming the method.
- Resuming a stream (`Last-Event-ID`). A stream the server breaks off fails the call, naming the request.
- The older transport that only speaks HTTP and server-sent events (protocol 2024-11-05), and the standing `GET` stream. Such a server fails at `initialize`, with its HTTP status or with `answered with … not JSON or an event stream`.
- Signing in by discovery (the server's protected-resource metadata, dynamic client registration). The OAuth endpoints are the install's, given with `connect`.
- Ending a session with `DELETE`: a session lasts for one call.

Also not carried: resources, prompts, listening to the server's notifications, and stdio servers.
