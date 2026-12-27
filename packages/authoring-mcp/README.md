# @listen-fire/authoring-mcp

The tools an agent uses to write, check, save and run movements, served over MCP for one tenant of your product.

- One HTTP handler: `createAuthoringHandler(host)`. Streamable HTTP, no sessions. Mount it at any path, for POST, GET and DELETE.
- Your `host.tenant(request)` runs first on every request. It returns that tenant's functions, or a refusal (a refused request sees no tools).
- A tenant's functions: its catalog snapshot and connections, its store of saved movements (with an atomic revision check), and optionally its runs, a checker of its own and a deeper describe. The types and their rules are in `host.ts`.
- The tools ask your catalog function for `fresh: true` on getStarted (a session's first call), on every save, and on describeConnection when the agent passes `fetchAgain` (its description tells the agent to, when the person says a system just changed). Every other read and check asks `fresh: false`. Serve `fresh: true` with the systems described then, and `fresh: false` with descriptions up to five minutes old: on the embedded host, `host.catalog(tenant, { purpose: 'now' })` and `{ purpose: 'editing' }`. Nothing asks again by itself.
- The language half is this package's: the handbook and its search, the checker, the digest of connected systems, and the save rules (check first; refuse what would not go live unless the agent has the user's consent; refuse a stale revision).
- The digest and describeConnection's answers are in the language's one notation, the one `listen-fire catalog` writes, from the engine's describing query (`describeCatalog`, `describeAddress` in `@listen-fire/movement-lang`). An edge is written as a program hops it, then where it lands, what it can do and the fields there: ``- -[:Replies]-> Message [w]: Text! text, `Reply Markup` json``. A plain edge only reads; `w` creates along it, `u` changes what it lands on in place. Each edge's line ends with the edges leaving where it lands (`→ Replies`). Field marks are `!` required, `*` identifying, `~` read only. This package only chooses how much to show (10 fields on an edge's landing, 40 at a place, 4 options per enum) and where each line goes. A `position` is a walk the checker reads.
- `@listen-fire/authoring-mcp/testing` is an in-memory host for tests.

docs/embedding.md ("Serving the authoring tools") shows the embed example serving it.
