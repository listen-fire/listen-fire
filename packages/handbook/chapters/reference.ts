import type { Chapter } from '../types';

export const reference: Chapter = {
  id: 'reference',
  title: 'Reference — the whole surface on one page (forms, operators, modifiers, pitfalls)',
  content: `## Reference — the whole surface on one page

A terse lookup, not a lesson. The teaching chapters explain *why*; this one is for refreshing a single rule mid-author — the exact spelling of an operator, the write modifiers, the \`unique by\` forms, a traversal head. Learn the language from the other chapters; come back here to check a detail. For one function's full entry — signature, presence, ordering, an example — the \`builtins\` chapter has a section per function (\`builtins#Number.sum\`).

### top-level

\`\`\`
import { fetchUrl } from plugins              # functions the platform ships, called by position, options last
import { \`Log Lead\`, Lead } from "lib/intake"  # exported declarations, by file path
import { \`Files Out\` as send } from "lib/out"  # rename on import with: as

inbox = connect \`@lf/resend\` using mail              # a system by its name
crm   = connect \`@lf/attio\` using acme_main          # with a stored connection, by its saved name
crm   = connect \`@lf/attio\` using acme_main { dryRun: true }   # dryRun is universal

signoff = "Thanks for writing to us."          # file-scope binding

function \`Intake\`(m: <inbox-[:Emails]->>) { … }  # declaration; one typed parameter — the email ITSELF (read \`m.Subject\` straight off it)
export function \`Log Lead\`(l: <Lead>) { … }    # shared across files
export node Lead { Name: <text> }              # a named structure; nest \`node <edge> { … }\` for related records
node Lead: "each lead" { Name: <text> "their name" }   # described: \`extract(content, Lead)\` uses its fields and words
node Contact extends Lead { Email: <text> }    # Lead's fields and nested nodes, then its own; redefining one is refused
type Thesis = <"Consumer" | "Infra">           # a name for a type, here a set of written values

listen to inbox-[e:Emails WHERE e.Key == "intake"]-> fire Intake { … }  # the one way an automation runs: declare its function here, or \`fire\` one by name
\`Log Lead\`(graph<Lead> { Name: msg.Subject })  # call a function; arguments are positional
doc = \`Email To Doc\`(msg)                      # a call's value: what the callee returned
fire \`Log Lead\`(lead)                           # start a new run of a top level function on the text the project holds now; this run carries on
function \`Label\`(name: <text>, tags: <text[]>, cfg?: <{ prefix: text, suffix?: text }>) { … }   # value parameters; convention: data, then a function, then options last; \`?:\` lets a caller leave the last one out
msg = graph<Message> { Body: m.Body, Files: m-[a:Attachments]-> { Name: a.Name } }   # a record built in memory, checked against a declared shape
return { title: msg.Subject, n: 2 }            # hand a value out of a body — several results in one dict or graph
f = (day: <date>) => { … }                     # a closure: a body run later, holding what was in scope here
inc = (v: <number>) => v + 1                   # an expression body; a closure bound to a name is called like any function: inc(2)
\`\`\`

\`=\` binds a name (instance, handle, extract graph, a bound block, a call's value, a closure, a plain value). Statements run top-to-bottom; a handle must be written before it is read. A function may call itself, declaring what it returns (\`f(n: <number>): <number>\`). A listened automation takes exactly one parameter; a library automation takes any number.

A variable may declare its type, written as a parameter's or borrowed from a field (\`stage: <crm-[:Companies]->.Stage> = flag ? "Seed" : "Series A"\`); the value must fit it, and the name has it.

\`return\` is the one way a value leaves a body — an automation's, a block's, or a closure's — and a \`return\` inside an \`if\` arm belongs to the body around it. A body with no \`return\` hands nothing back, so it runs as a statement and cannot be bound. A closure is a value but not data: keep it in a variable, hand it to \`until\`, \`race\` or \`all\`, or pass it to a parameter whose type is a closure type (\`<(c: <Company>) => <text>>\`) — never in a list, under a key or in a field.

### types-and-brackets

Types **always** wear angle brackets; positions, scalar values, and handles **never** do.

- Brackets: automation params (\`m: <inbox-[:Emails]->>\`, \`root: <crm>\`), variable types (\`s: <Thesis> = …\`), extract field annotations (\`amount: <number>\`, borrowed \`stage: <crm-[:Requests]->.Stage>\`), declared fields (\`Name: <text>\`), \`is\` tests (\`rec is <crm-[:Companies]->>\`), explicit polymorphic targets (\`match a-[:related]-><Companies> { … }\`).
- No brackets: write targets (\`write crm-[:Companies]->\`), traversal hops and edge names, \`unique by\` components, call arguments, per-family answer types (a \`Check\` answers boolean, a \`Provide\` answers whatever its \`Answer Type\` names — no bracket-generic syntax).
- Primitives: \`<text>\`, \`<number>\`, \`<boolean>\`, \`<date>\`, \`<datetime>\`, \`<file>\`, \`<json>\`. Borrowed path: \`<instance-[:record_type]->.field>\`, naming the record type, or a node you declare, \`<Ops.Name>\`; a nested node is an edge, \`<N-[:M]->.Name>\`. An extract or declared field may add \`| null\` (\`<text | null>\`): a missing one arrives null. So may a parameter, a return or a typed variable (\`<number | null>\`), read as any value that may be absent.
- One of several record types: \`n: <crm-[:Memo]-> | crm-[:Remark]->>\` takes a Memo or a Remark. It reads, walks and writes only what every member has, and takes a value of any member, or of a union whose every member it holds. \`is\` narrows it: \`if (n is <crm-[:Memo]->>) { … n.Mood … } else { … n.Tone … }\`, and below an arm that always returns or fails, it is the rest.
- A name two types of one connection show (two bases each with a \`Deals\` table) is written by the walk to the one you mean: \`<pipeline-[b:Bases WHERE b.Name == "Ops"]->-[:Deals]->>\`. The \`WHERE\` reads only its own hops' fields and literals.
- A list of records: \`<crm-[:Company]->[]>\`, or \`<Co[]>\` by the name of a \`type Co = <crm-[:Company]->>\` or a node. Group only a union or members that may be absent: \`<(crm-[:Company]-> | null)[]>\`.
- A walk off a union lands the same way: where a Person's \`Notes\` land on a Memo and a Company's on a Remark, \`crm-[:Subjects]->-[n:Notes]->\` lands a Memo or a Remark, narrowed by \`is\` as above. So is a \`? :\` or \`??\` of records of different types.
- A type's name: \`type Score = <number | null>\`, then \`<Score>\` anywhere that type goes. \`<Score[]>\` is a list whose members may be absent, \`<(number | null)[]>\` written in place; a \`<number[]>\` does not take one.
- A set of written values, \`<"Consumer" | "Infra">\`, named for an extraction's field (\`type Thesis = …\`, then \`<Thesis>\`), constrains the extraction to those values, tells the model which to pick from, and flags a literal that is not one of them; the values are ordinary text everywhere else.
- \`<json>\` is a **structured value** — an object or list literal written verbatim into a field that takes one (a system's own rich-message document; its chapter names the field). Opaque: pass it through, never operate on it. Keys inside an object literal are comma-separated; a write body's fields are newline-separated.

### naming-and-backticks

- **Bare** identifier — a single word with no spaces: \`msg.Subject\`, \`Name:\`, \`Owner\`, \`company.url\`.
- **Backticks** wrap any name with spaces, *anywhere it appears*: a field (\`msg.\`Sender Name\`\`), a write target's edge (\`write crm-[:\`Sales Pipeline\`]->\`), a declared node (\`node \`Deal Intake\` { … }\`, \`rec is <\`Deal Intake\`>\`), a credential or automation name, and a field read through an alias inside \`WHERE\` / \`ORDER BY\` (\`c.\`Created At\`\`).
- **Double quotes are always a literal string.** \`Name: "Subject"\` writes the word "Subject"; a field read needs a position — \`Name: msg.Subject\`.
- Keep the names you coin bare (binding names, import aliases) — backticks work there too, but bare reads best. Alias an awkward credential name to a bare one on import.
- **A name you coin is never a word of the language**: the words that start a statement, the core words, the namespaces, and the words an expression reads as themselves in any letter case (\`true\`, \`false\`, \`null\`, \`in\`, \`and\`, …). Binding one is refused, with a name to use instead (\`all = …\`: call it \`theAll\`); \`run\` is refused only as a binding, so a parameter may be called \`run\`. They are \`ai\`, \`all\`, \`and\`, \`await\`, \`Boolean\`, \`callback\`, \`coalesce\`, \`contains\`, \`count\`, \`Currency\`, \`Date\`, \`DateTime\`, \`delete\`, \`Dict\`, \`edge\`, \`else\`, \`end\`, \`exists\`, \`export\`, \`extract\`, \`extractOne\`, \`fail\`, \`false\`, \`File\`, \`filter\`, \`fire\`, \`first\`, \`function\`, \`if\`, \`import\`, \`in\`, \`Json\`, \`link\`, \`List\`, \`listen\`, \`map\`, \`members\`, \`movement\`, \`not\`, \`null\`, \`Number\`, \`only\`, \`or\`, \`race\`, \`reduce\`, \`refresh\`, \`return\`, \`shape\`, \`sleep\`, \`sort\`, \`Text\`, \`then\`, \`true\`, \`unlink\`, \`until\`, \`Url\`, \`write\`.

### operators-and-functions

- Compare: \`==\` \`!=\` \`<\` \`<=\` \`>\` \`>=\`. Binding is \`=\` (never a comparison). Logic outside walk brackets: \`&&\` \`||\` \`!\`, \`x != null\`, \`exists(walk)\` or \`exists(x)\`, \`rec is <type>\`. Inside walk brackets the logic is SQL: \`AND\` \`OR\` \`NOT\` \`IN\` \`IS\`, where \`IN\` tests a field against written values (\`d.Stage IN ["Won", "Lost"]\`); a function is spelled as outside them (\`Text.lower(c.Name)\`, \`exists(c-[:Team]->)\`), and a field is read through the alias.
- Fall back: \`a ?? b\` is \`a\` when it has a value, else \`b\` (an empty text is a value), typed as either side (\`n ?? "n/a"\` is a number or a text). Beside \`&&\` or \`||\` it needs parentheses, as in TypeScript.
- Containment, inside brackets and outside: \`Text.includes(x, "pdf")\` on text, \`List.includes(xs, v)\` on a list.
- \`is\` also takes a declared node (\`rec is <Contact>\`): true when the record carries every field that structure declares — nested nodes don't gate it, extras allowed. Narrows the same way.
- Aggregates / lists: \`Text.concat(a, b)\`, \`only(…)\` (the one that matched — fails the run on more than one), \`count(…)\` (a walk or a list), \`Number.sum(…)\`, \`Number.average(…)\` (always present), \`Number.smallest(…)\`, \`Number.largest(…)\` (\`T | absent\`), \`List.from(…)\`, \`List.compact(a, b)\` (flat, nulls dropped), \`Text.join(list, ", ")\`, \`Number.sort(list)\` / \`Number.sort(list, { order: "desc" })\` / \`Number.sort(list, (r) => r.score)\` (also \`Text.sort\`, \`Date.sort\`, \`DateTime.sort\`, named for what they compare), \`[a, b]\` (list literal). \`Text.join\` / \`first\` / \`List.last\` / \`xs[n]\` need a sequence: a \`Text.sort\` (or its siblings), an \`ORDER BY\` on the hop, or a relationship the source keeps in order.
- Dicts: \`{ k: v }\` (dict literal, text keys only), \`d.k\` or \`d["k"]\` (lookup — present for a key the literal wrote, refused for one it did not, \`T | absent\` for a computed key or a dict of unknown shape). \`xs[n]\` — a number index, \`T | absent\`, same ordering need as \`first\`.
- Calls nest inside any expression and run left to right, arguments before the callee; \`c ? a : b\`, \`&&\`, \`||\` and \`??\` short-circuit; a call that may wait is only for a statement on its own line. A list literal is a tuple and can splice with \`...list\` (including a walk read for a field, \`...m-[a:Attachments]->.File\`). \`Json.stringify(value)\` writes a value out as text for a prompt.
- Value iteration (each takes a function, \`(member) => { return … }\` or \`(member) => expression\`): \`map(list, f)\` and \`map(list, f, { onError: "warn", concurrency: 4, initialConcurrency: 1 })\` (alone may skip \`return\`; legal as a bare statement too; \`filter\` takes the same settings), \`filter(list, f)\`, \`reduce(list, f, start)\` (needs an ordered list; \`f\` is \`(carried, member)\`), \`List.groupBy(list, key)\` → dict of lists, \`List.keyBy(list, key)\` → dict of members (a repeated key fails the run); \`Dict.keys(d)\`, \`Dict.values(d)\`, \`Dict.entries(d)\` → a dict's keys, values or \`{ key, value }\` entries, in no order; \`List.distinct(list)\` → each value once, in first-seen order. The function may \`await\`: each member waits on its own, and the op finishes once every member has.
- \`members(<T>)\` — a closed type's values, in declaration order. Refused on a known-values (open) field.
- Value-level conditional: \`cond ? a : b\` (the \`if\` statement branches statements).
- Strings: double-quoted, may span newlines, and interpolate with \${…} — including directly inside a call argument, e.g. \`fail("no company in \${msg.Subject}")\`. An interpolated \`T | absent\` value prints as nothing. A list is refused (\`MOV_TEXT_PART_LIST\`): write its join, \`"Tags: \${Text.join(tags, ", ")}"\`.
- Text and number helpers (always there): \`Text.trim\` \`Text.lower\` \`Text.upper\` \`Text.length\` \`Number.toText\` \`Text.split\` \`Number.abs\` \`Number.round\` \`Number.floor\` \`Number.ceil\` \`Number.parse\` \`Number.max(a, b)\` \`Number.min(a, b)\` \`Number.trunc\`. A list's length is \`count(xs)\`. \`Number.pow\` \`Number.sqrt\` \`Number.modulo\` \`Number.log\` \`Number.toBaseText\` and the bitwise functions answer absent where a number has no answer (the built ins chapter has each). \`Text.length\` counts what a person sees as one character, a flag or an accented letter as one; \`Text.startsWith\` \`Text.replaceAll\` \`Text.slice(text, start, end?)\` \`Text.padStart\` and the other text functions count the same way.
- Unary minus: \`-x\`, \`-(a + b)\` — arithmetic negation; the traversal \`-[\` form is unrelated.
- Remainder: \`a % b\` — same precedence as \`*\` \`/\`, TypeScript semantics (the sign follows the dividend: \`-7 % 20\` is \`-7\`).
- Parsers: \`Date.parse(text)\`, \`DateTime.parse(text)\`, \`Number.parse(text)\` (absent when the text is not one).
- Namespaces (deterministic, \`Namespace.member(…)\`): \`Currency.numberFromFigure\`, \`Currency.codeFromFigure\`, \`Currency.formatFigure(number, code)\` → \`text | absent\` (a money figure, the inverse of \`numberFromFigure\` — a symbol where the code has one, the code after a space where it doesn't), \`Date.parse\`, \`Date.addDays\`, \`Date.daysBetween(from, to)\` → \`number\` (whole calendar days, negative when \`to\` is the earlier; \`from\` and \`to\` each take a date, so text is read with \`Date.parse\` first and a datetime's day is \`DateTime.toDate\` of it, its day in UTC; \`| absent\` from an absent argument), \`Date.format(value, "MMMM D, YYYY")\`, \`DateTime.toIso\`, \`Date.today("Europe/Berlin")\`, \`DateTime.at(date, "07:00", "Europe/Berlin")\`, \`Text.regexExtract\`, \`Text.slug\`, \`Text.pairs(record, separator?)\` → \`text\` (\`key=value\` pairs in written order, joined by \`separator\` — default \`" | "\` — nested nodes/edges skipped), \`Url.host(text)\` → \`text | absent\` (the host, lowercased, \`www.\` kept — takes a full URL or a scheme-less address like \`acme.com\`; absent for an email or text naming no address), \`Url.parse\` \`Url.toText\` \`Url.origin\` \`Url.merge\` \`Url.pathSegments\` \`Url.parseQuery\` \`Url.queryToText\` \`Url.percentEncode\` \`Url.percentDecode\` (read and write a URL by RFC 3986; text that is no URL, or a broken percent escape, answers absent — the built ins chapter has each), \`Number.format(number, "compact" | "grouped")\` → \`text | absent\` (\`"compact"\` abbreviates with K/M/B/T, \`"grouped"\` adds thousands separators — the style is a checked literal).
- At random: \`Number.random(max)\` → \`number | absent\` (a whole number from 0 up to, not including, \`max\`), \`List.shuffle(list)\`, \`List.sample(list, count)\` (in no order). Each run draws from its own seed, which \`listen-fire runs show\` shows and \`listen-fire run --seed <n>\` repeats. Not for secrets or anything an attacker must not guess; a listen's filter or an await's \`WHERE\` cannot draw.
- Time zones: \`Date.today(zone)\` is the day it is there (the run's firing moment, one answer per run); \`DateTime.at(date, time, zone)\` is the instant a wall-clock time names there. Move days with \`Date.addDays\` on the date and anchor each end of a window separately — daylight saving then takes care of itself. Zone and time are literals, checked when you save.
- File artifact: \`File.from(content, "text")\`, or a PDF from the \`@lf/pdf\` plugin, \`pdf.render(content)\`. The other way: \`File.read(file)\` → \`text | absent\`.
- Text pieces: \`Text.chunks(text, { size, overlap })\` → a list of text, each piece at most \`size\` characters; \`unit:\` takes \`"chars"\` and nothing else. \`{ entities: 20 }\` in place of \`size\` cuts on whole lines by the records a piece is expected to yield; exactly one of the two is written.
- Integration functions (e.g. a target's own message builder) run **only as the value of the write field that advertises them**.

### meta-fields

\`@\`-prefixed values from the run itself; read like any other value. Two: \`@current_date\` (\`YYYY-MM-DD\`) and \`@current_timestamp\`.

### writes

\`\`\`
company = write crm-[:Companies]-> {
  Name:      msg.Subject      # plain — overwrites every run
  Owner   ?: msg.From         # set-if-empty — leaves an existing value alone
  Tags    +: ["inbound"]      # append to a multi-value field (duplicates allowed)
  Sources +?:["email"]        # append only what's missing (set-union)
  ?...e                       # every field of e (extracted, <Decl>-typed, or a graph), set-if-empty; \`...e\`: plain
  unique by (Domain)          # identity — repeats update instead of duplicate
}
\`\`\`

\`unique by\` forms:
- \`unique by (Domain)\` — one component.
- \`unique by (\`First Name\`, \`Last Name\`)\` — comma = AND (all must match).
- two \`unique by\` lines — OR of the AND-groups.
- \`unique by (parent, Stage)\` — a handle component scopes identity to that parent.
- \`unique by (FUZZY Name)\` — similarity match (when the target supports it).
- \`unique by (Domain, FUZZY Name)\` — mix exact and fuzzy.
- \`unique by (parent, Stage == "Seed")\` — a component pinned to a value.
- \`unique by (Name, Updated WITHIN 30d)\` — a non-equality component narrows the candidates its own line's key found; it reads only the candidate's fields (a missing field fails it, except \`!=\`). Test anything else on the target's \`WHERE\`.

Connecting records (write related records **along their edges**, never as flat rows):
- \`write company-[:Notes]-> { … }\` — linked write off a parent handle.
- \`write (a-[:agreements]->, b-[:agreements]->) { … }\` — one record under several parents; \`unique by (a, b)\`.
- \`link champion -[:led]-> part\` — connect two records already bound.
- \`p = match c-[:portfolio]-> { unique by (Name), Name: "Fund III" }\` — find by identity, never create or write; the result is the record or absent, so test it (\`if (p != null) { … }\`) before reading it.
- \`match crm-[c:Companies WHERE exists(c-[:Team]->)]-> { … }\` — a \`WHERE\` on the target's final hop limits which existing records may be matched (\`write\` still creates when none is left).
- \`if (p != null) { link c -[:portfolio]-> p }\` — \`match\` first, then link the guarded record.
- \`write record { Status: "Customer" }\` — in-place update of a held/traversed record (no \`unique by\`).
- \`unlink a -[:related]-> b\` — sever an edge. \`delete stale\` — remove a record (only when removal is the automation's purpose).

A reference field set by assigning a handle (\`Partner: pa\`) is rejected — use the structural forms above. Required fields must all be set on a create.

### traversal-and-query

Repetition is a position-valued path followed by a block — there is no loop keyword.

\`\`\`
msg-[a:Attachments]-> { … }                       # block; a names this item's position
msg-[f:Attachments WHERE f.type == "application/pdf"]-> { … }   # hop filter
msg-[:Attachments]->.Name                         # a read off a hop that holds many: a list
msg-[:Sender]->?.Name                             # (one or none): may be absent
n-[:Repository]->.Name                            # (one): the value
alias-[:edge]->-[:edge]->                          # chained hops
crm-[c:Companies WHERE c.Stage == "Open" ORDER BY c.\`Created At\` DESC LIMIT 10]-> { … }   # query
\`\`\`

- \`ORDER BY <key>\` with \`ASC\` (default) or \`DESC\`, where the key is a field of the records the hop yields or any expression over one of them (\`ORDER BY p-[:Company]->?.Name\`); \`LIMIT n\` (pair it with an \`ORDER BY\` unless the relationship is ordered by nature); \`WITHIN 30d\` (\`d\` / \`h\` / \`w\` recency).
- Binding a block collects what its iterations \`return\`ed: a returned value gives a **list**, one entry per item (\`names = … { return c.name }\` then \`Text.join(names, ", ")\`); a returned record gives those records, walked like any position (\`orgs = … { return write … }\` then \`count(orgs)\`, \`orgs-[n:Notes]-> { … }\`). No \`return\`, nothing to bind.
- A block alias does not exist outside its braces. Whether a filter pushes down to the source or runs in-app is the source's call, not yours.

### branching

\`\`\`
if (Text.includes(msg.Subject, "order")) { … } else if (rec is <crm-[:People]->>) { … } else { … }
fail("unexpected record kind")                   # abort the whole run with a reason
\`\`\`

\`==\` compares (not \`=\`). An \`else\` already means "not the if" — don't re-test it. A plain \`if\` with no \`else\` already does nothing; keep \`fail(…)\` for genuine failures.

### presence

\`\`\`
n = only(company-[t:Notes WHERE t.Title == "Brief"]->)   # T | absent — a lookup that might match nothing
d = first(company.Domains)                 # T | absent — same, over a field
t = n?.Title                               # reads through n: absent when n is
if (n?.Title != null) { … }                # proves n and n.Title present INSIDE this arm
if (n == null) { fail("no notes found") } # guard clause — n is present for every line after
if (n != null) { … }                       # narrows n present INSIDE this arm only
x = d != null ? "\${d}" : ""                # narrows d present in the true arm only
Field ?: d                                 # '?:' takes a maybe-absent value, no guard needed
\`\`\`

\`first\`/\`List.last\`/\`Number.smallest\`/\`Number.largest\`/\`xs[n]\` over anything that can come up empty, and a named \`match\` that found nothing, type \`T | absent\`. Using such a value where a present one is required — a write or traversal target, a field read with \`.\`, an ordered comparison (\`<\` \`<=\` \`>\` \`>=\`) — is refused until narrowed, naming the fix. \`==\`/\`!=\` against \`null\` is the presence test (loose: \`null\` and absent mean the same thing); against any other value a maybe-absent side needs no guard (absent is never equal to a present value), and a condition (\`if\`, \`? :\`, \`&&\`/\`||\`/\`!\`) reads a missing boolean as false. Both sides must still match in kind. \`exists(…)\` takes related records (\`exists(msg-[:Attachments]->)\`) or a value (\`exists(x)\`, \`exists(x?.Field)\`: the same test as \`x?.Field != null\`); \`x != null\` and \`x == null\` take a bound name or a field read off one, and a proven field proves the record it came off, as a proven record proves the path to it (\`c.Previous.Score != null\`). A call to the right of a test (\`exists(c.Previous) && f(c.Previous.Stage)\`) is checked under it. A field may hold a record, a value read with \`.\` (\`c.Current.Stage\`): it has fields only, no edges, and the record as it is now is reached by its edge (\`c-[:Record]->\`). A field is never read with \`.\` through a value that may be absent: any of the above, a call's result (\`only(…).F\`), an index read (\`xs[0].F\`), a change's row (\`c.Previous\` is absent on a created row) or a map member. Read it with \`?.\` (\`n?.Title\`, \`c.Previous?.Stage\`), absent when the value is, or test it first: \`exists(c.Previous) && c.Previous.Stage == "Applied"\`, \`!exists(c.Previous) || c.Previous.Stage != "Interview"\`, or inside \`if (exists(c.Previous)) { … }\`. A test of an index read at a literal (\`exists(xs[0])\`) proves every later \`xs[0]\`. A WHERE writes them \`AND\`, \`OR\`, \`NOT\`.

### listeners

\`\`\`
listen to inbox-[e:Emails WHERE e.Key == "intake"]-> fire Intake { … }      # e is what landed
listen as "Nightly digest" to cron-[t:Ticks WHERE t.Schedule == "0 9 * * 1" AND t.Zone == "Europe/London"]-> fire \`Weekly Digest\` { … }
listen to crm-[:Companies]->-[c:Changes WHERE c.Kind == "created"]-> fire \`On New\`   # a function several listens fire
listen to manual-[go:Invocations]-> fire \`On Run\` { … }      # manual / on-demand, always connected
\`\`\`

A listen is a traversal from a connection, ending on an edge its system announces arrivals on. \`fire Name { … }\` declares the function it runs once per arrival: the last hop's alias is what landed, typed by the path (an earlier hop's alias is not in it), and nothing else calls it. To run one function from several listens, declare it with \`function\` and \`fire\` it by name; its parameter is typed by what lands (\`<cron-[:Ticks]->>\`). An edge every team shares (\`Ticks\`, \`Emails\`) needs a \`WHERE\` naming its values. The \`as\` alias goes right after \`listen\`, before \`to\`. A manual run *is* the submit-text/files channel: what landed (\`go\`) holds it, so read \`go.Text\` and traverse \`go-[:Files]->.File\` (both optional). Pausing = commenting the \`listen\` line out. There is no \`run\` statement.

### reviews

A run waits on what arrives on an edge of a record it holds: write the record, then \`await\` the edge, in a \`race\` with a \`sleep\`.

\`\`\`
msg = write ops-[:Messages]-> {
  Message: "Pursue this?"
  Buttons: [{ Text: "Pursue", Value: "pursue" }, { Text: "Pass", Value: "pass" }]
}

r = race(
  () => {
    press = await msg-[:Interactions]->        # one press
    return only(press-[:Actions]->)?.Value      # "pursue" | "pass", from the Buttons written
  },
  () => {
    reply = await new msg-[:Replies]->         # only a reply arriving from now
    return reply.Message
  },
  () => { await sleep(2d) },                   # the default when nobody answers in time
)
if (r[0] == "pursue") { … }
if (r[0] == null && r[1] == null) { … }        # nobody answered: the safe default path

q = write asks-[:Check]-> { Prompt: "Pursue this?" }                 # q.Url; its Response answers, Answer a boolean
both = all(f, g)                                                     # all at once, one slot per function
await until(() => { refresh co; return co.Stage == "Won" }, { every: 1h })   # re-check a condition on a cadence
\`\`\`

- \`await x-[:E]->\` takes the first match already on the edge, in the order its system keeps, or else the first to arrive. \`await new x-[:E]->\` takes only one arriving after \`x\` entered the run: the trigger and each record its arrival carries entered at delivery, any other record when the run reached it.
- Only an edge its system announces can be awaited. The head is a bound name, and the wait takes one hop off it.
- What \`await\` binds is always there. A record deleted while the run waits leaves the wait waiting, so race it with a \`sleep\`.
- A \`WHERE\` that reads a record the run holds reads it once, when the wait is reached.
- Durations: \`30s\` \`90m\` \`4h\` \`1d\` \`1h30m\`.

A call stays in the run and its saved text. \`fire Name(args)\` starts a new run of a top level function on the current text, and the run that fired carries on. The target is a \`function\` of this file or an imported one; arguments are values, records and files, never a closure. They are checked against the current parameters when the fire happens, and a function that is gone or arguments that no longer fit fail the fire and the run (\`MOVENG_FIRE_MISSING\`, \`MOVENG_FIRE_MISFIT\`). At most \`fireLimit\` fired runs are open at once (10000 by default, in \`lf.yaml\`; \`MOVENG_FIRE_CAP\`). Checker: \`MOV_FIRE_NOT_FUNCTION\`, \`MOV_FIRE_NOT_TOP_LEVEL\`, \`MOV_FIRE_CLOSURE_ARG\`, \`MOV_FIRE_OUTSIDE_FUNCTION\` (a \`fire\` outside a function, a walk at the top of a file included).

\`await\` marks the wait itself — \`await msg-[:Interactions]->\`, \`await sleep(2d)\` — and \`race(…)\` only says how several waits combine (the first one), so it is written without \`await\`: its arms wait, and the run parks where they do. An arm is a **function**, passed as an argument — \`() => { … }\` in place, or the name of one declared elsewhere — taking no parameters and capturing everything in scope where it is written. The value is a receipt of one slot per arm in the order written, read as \`r[<index>]\` and holding what that arm \`return\`ed: only the arm that settled first has its slot filled, so a null test on a slot is the branch (arms settling in the same moment all land, and arms still parked are dropped where they stand — what they had already done stays done). To wait for **every** one, use \`all\`: \`r = all(f, g)\` runs them at once, needs no \`await\` (an arm that waits parks the run), and \`r[i]\` is what function \`i\` returned, every slot filled. \`all(f, g, { concurrency: 1, onError: "warn" })\` takes \`map\`'s settings: how many run at once, and whether a failing arm leaves its slot null instead of failing the run. A function that hands nothing back has an always-null slot either way.

\`until\` re-checks its condition every \`every:\` (1m floor) and resumes when it holds; the condition is a closure or a plain boolean expression, reads only, and takes no parameters. \`refresh <handle>\` re-reads a written record so the next check sees it as it is now. An \`until\` condition may not wait, directly or through a function it calls: a run cannot be resumed there (\`MOV_WAIT_NOT_RESUMABLE\`). Do the waiting in the automation itself.

### extraction

\`\`\`
companies = extract([msg.Body, ...msg-[a:Attachments]->.File], Company, { tier: "careful" })   # a list of Company records
details   = extractOne([...content, Json.stringify(c)], CompanyDetail, { tier: "careful" })   # the single record, or absent
people    = extract(content, node Person: "each person named" { name: <text> "their name" })   # a shape written in place
page      = fetchUrl(c.website)                                                              # a plugin: by position, options last; absent when it finds nothing
\`\`\`

Content is a list (shared content first, record-specific content last, so repeated calls hit the prompt cache); the shape is a declared \`node\`; settings are \`tier\` (\`"quick"\` / \`"careful"\` / \`"thorough"\`), \`model\`, \`effort\`. The description carries cardinality ("the company" = one; "each company" = all). \`map(…, f, { initialConcurrency: 1 })\` warms the cache before the fan-out. An extraction writes nothing — writes are separate statements.

### pitfalls

- **Quoting the wrong way.** \`Name: "Subject"\` writes the word; a read needs a position — \`msg.Subject\`.
- **\`=\` in a condition.** Comparison is \`==\`; \`=\` binds names.
- **Comparing across types.** \`==\` / \`<\` / … only make sense within one kind — coerce one side (\`Date.parse(…)\`, \`Number.parse(…)\`).
- **Joining strings with \`+\`.** \`+\` is arithmetic; a non-numeric operand is refused when you save. \`"\${…}"\` interpolation is the string-building form (\`Text.concat\` also works; interpolation reads as what it produces).
- **Extraction where a plain read or a namespace function works.** Read the field, or use \`Date.\` / \`Currency.\` / \`Text.\` for deterministic jobs.
- **A bare name from nowhere.** Everything is imported, bound, or a parameter.
- **Guessed type or field names.** Targets are workspace-specific (\`crm.Company\` vs \`crm.Companies\`) — read the live schema.
- **Reading before binding.** A handle bound later cannot be read earlier; reorder.
- **Forgetting \`unique by\` on entity targets.** Anything a later event can mention again needs identity, or you mint duplicates.
- **\`:\` where you meant \`?:\`.** Plain \`:\` overwrites every run; owner-style fields want set-if-empty.
- **Assigning handles to reference fields.** \`Partner: pa\` is rejected — use a linked / tuple target or \`link\`.
- **Writing into a declared \`node\`.** A declaration names a structure, not a system that stores anything — build the record with \`graph<Shape> { … }\` and pass that.
- **Leaving related records unconnected.** The most common and costly miss: after the run, every related record should end up attached, not standalone.
- **Writing fields in a \`match\` body.** A match finds; it never writes. To update, use \`write … unique by\`.
- **Reaching for a loop.** Enumeration is a traversal-headed block, not a loop.
- **Using an alias outside its block.** \`return\` what the rest of the automation needs from the block.
- **Listening to an adapter type instead of an instance.** Connect first; listen to the instance.
- **Reading an answer before it arrives.** An answer binds only after the \`await\` on its edge (\`press = await msg-[:Interactions]->\`).
- **Guarding what an \`await\` bound.** It is always there, so an \`if (x == null)\` after it never runs; a deleted record leaves the wait waiting instead.
- **Running several functions at once.** \`race(f, g)\` takes the first to finish and \`all(f, g)\` every one. The arms are the call's arguments, with no \`await\` in front: the wait is the \`await\` inside an arm. An arm is \`() => { … }\` or the name of a declaration; a plain value or a bare block is refused when you save.
- **Leaving a wait with no timeout.** An \`await\` on a person or a system waits forever when nothing comes, or when its record is deleted; race it against \`() => { await sleep(2d) }\` so a default takes over when time runs out.
- **Expecting one extraction per piece from a list.** \`extract(pieces, Shape)\` reads them all as a single job; \`map(pieces, (p) => extract([p], Shape))\` is the per-piece form.
- **Verifying from the target system only.** The run record shows what was sent and why; read provenance before editing the automation.
- **Using a maybe-absent value unguarded.** A write/traversal target, a link end, a field read with \`.\`, or an ordered comparison off a \`first\`/\`List.last\`/\`Number.smallest\`/\`Number.largest\`/\`xs[n]\` result or a named \`match\` is refused until narrowed — guard with \`if (x == null) { fail(…) }\` (or an \`else\` arm), \`x != null\`, or \`?:\` on the write field, or read the field with \`x?.Field\`.
- **Binding a field just to test it.** \`x.Field != null\` reads the field directly (\`x?.Field != null\` when \`x\` may be absent, which proves \`x\` and \`x.Field\` present); no intermediate binding.
- **Keeping a closure as data.** A closure lives in a variable or a parameter, or is passed as an argument where it is written (\`map(xs, (x) => …)\`, \`all(f, g)\`). In a list, under a key, in a field or as what a \`map\` returns it is refused when you save.
- **Calling something that may not be a function.** A name is called when its type shows it is a closure (\`g = label\` then \`g()\`, a closure-typed parameter); a value that may be something else is refused when you save.`,
};
