# @listen-fire/movement-lang

## 0.18.1

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.18.0

### Minor Changes

- 39d63ea: A `resolveEntity` candidate may carry `exact` (adapter protocol 2.13, listen-fire 0.18.0). `true` says the module's own rule found this record, and `unique by (FUZZY …)` takes it without asking the judge when it is the only exact candidate, even beside near ones; `false` says it is never taken without the judge; a candidate with none is compared on the written fields as before. Two exact candidates go to the judge. A value that is not `true` or `false` fails the write by name. A module states no minor for it: an older host ignores the member and asks the judge.
- 86c3563: A module that stops a walk at a ceiling of its own can say so. The last page of `iterateRelatedPage` may carry `more: true`, and an edge may declare a `ceiling`, the most records one walk answers (adapter protocol 2.12). A walk a module cut fails with `MOVENG_WALK_CUT` unless its `LIMIT` was reached and the module sorts in the walk's order; one the engine sorts fails, with a sentence added to the text. The same holds for a walk inside an expression and for an `EXISTS` over a module that streams: they now read through the paged call. A module that offers only `getRelated` cannot say it cut, and its walks are not checked.
  
  `listen-fire check` warns of a hop over an edge that declares a `ceiling` with no `LIMIT` within it, or with an `ORDER BY` the module does not apply (`MOV_WALK_CEILING`): "Every run reads at most N records of 'X', the module's own ceiling; with no LIMIT the run fails when there are more." The module applies a walk's order when the `ORDER BY` is the edge's declared natural order, its field and direction, whatever the field's type.
  
  A walk's kept records are one count for the walk statement, across its start records and hops, against `MOVEMENT_MAX_COLLECTION_ITEMS` (1,000,000 by default). The walk fails while it fetches, naming the walk, and not after every record is held.
  
  ### Breaking
  
  - From 0.18.0 a walk a module cut at its own ceiling fails with `MOVENG_WALK_CUT` where it used to end short without a word. Why: a program that read the first records of a list as if they were the whole list gave a wrong answer and no sign of it. What to change: add a `LIMIT` with an `ORDER BY` the module applies, narrow the `WHERE`, or raise the module's ceiling setting (Gmail's `search_ceiling`).
  - From 0.18.0 a walk inside an expression, and an `EXISTS`, over a module that streams reads through the paged call, so a cut list fails them too. An `EXISTS` stops at the first record that holds and is then true; over a cut list it fails only when no record it read holds: narrow the `WHERE`.
  - From 0.18.0 a walk that keeps more than `MOVEMENT_MAX_COLLECTION_ITEMS` records fails while it fetches. What to change: nothing, unless a walk held over a million records; then narrow it.
- 0.18.0, a new compatibility key. Its breaks: the download carries no adapter module and no plugin but `web`, so each is installed with `listen-fire add`; `@lf/forms` is removed; `@lf/email` is split into `@lf/resend` and `@lf/mailgun`; `@lf/google-sheets` is part of `@lf/google-drive`; the Telegram module has no linked identities; listen-fire builds no model client in, and the Anthropic client is the module `models=@lf/anthropic`; the Node judge, the Node Postgres limiter and four Node modules leave the release, and a project adds the module that replaces each; WhatsApp is reached through Meta only; a module that fills a role is written `role=@scope/name`, and the parts built into listen-fire are named for the role they fill (`store=@builtin/postgres`, and an old name is refused with its new one, `BUILTIN_NAME_RETIRED`); the Slack module's environment variables are settings; `@lf/system` is the unit `system`; the Affinity module asks no model and its `Full name` is read only; every Postgres address requires TLS unless it says `sslmode=disable`; the limiter slot's wire carries lengths of time, a `limiter.acquire` needs `holdMs`, and a declared rate is a token bucket; a run's limit counts requests to outside systems; a module's answer is refused above `maxAnswerBytes`; a walk a module cut at its own ceiling fails; a private key in an ordinary credential field is refused; a `fire` stores the files it passes, a file read that cannot get the bytes fails the step, and a stored file nothing mentions is deleted; a credential field named `baseUrl` no longer lends its address by that name; a WebAssembly module a Node host runs has 300 seconds for each call; the lock reader in `@listen-fire/embed` refuses `capabilities` it does not know; the modules read a list to its end or fail, and a write that may have been made is not sent again. A pin of `0.17.x` is refused by name, and `listen-fire upgrade` moves it once every file checks clean. The wasm artifacts are rebuilt. The guide is `docs/language/migrating-to-0.18.md`.

### Patch Changes

- dde1d33: A walk from a system's root whose filter listen-fire applies itself reads the whole collection on every run. The check warns on one (`MOV_HOP_FILTER_ENGINE`) where the module says the collection holds 10,000 records or more, or does not say how many, for every module, including one that declares no abilities. A module says it with `expectedRecords` on the collection's entry point, and a rough order of magnitude is enough; the catalog snapshot carries it on the collection and stays at contract version 3. Slack states about 1,000 channels and 1,000 users, so a walk over either is not warned. Affinity states 100,000 organizations and 100,000 persons, so a walk over either is. Affinity's opportunities, reminders and list entries, and Airtable's bases and tables, are stated small; an Airtable table's rows state no size. The handbook's traversal chapter says when the check warns.
- 51f4ac4: `listen-fire modules test` now lets your fake see the address your module asked at, so a fake that answers with links to itself (GitHub's notifications do) leads the module back through the test's proxy instead of to a place the module will not send its token.
- 338280c: listen-fire runs a module that offers functions as a WebAssembly component, including one added from a registry: `check` knows its functions and `run` calls them, as when the module runs in Node. Before, such a module added from a registry was taken for one with records, and `credential add` told you to connect it.
  
  `listen-fire modules test` now tests a module that offers functions: it runs the programs in the module's `kit-calls` folder (`lf.kit.calls`), fails when a function is called by none of them, and runs the passes that break the service's answers. A module that calls no service may leave `fake` and `credential` out of `lf.kit`; those passes are then reported as not applicable. A module with records and no `lf.kit.fake` is refused in the same words as before.
  
  A pass that broke nothing no longer says `pass`, for any module. When the programs sent no request of the kind the pass breaks (a module that only reads has no write to break), the pass says `not applicable` and why, for example `not applicable: no write was sent`, and counts as neither a pass nor a failure. For a module with records whose write programs send writes, the output is unchanged, except that a pass which troubled no request is reported `not applicable` where it said `pass`, for a whole pass or for one program inside a pass.
- 5f367c4: A record comes with the fields the program reads. The request for a step's records (`getRelated`, `iterateRelatedPage`) may carry `fields`, and each record answered may carry their values in `fields`; the engine reads a value that came with a record and calls `getFieldValue` only for one that did not. The kit's `relatedWithFields` builds such a record. Airtable sends every named field; Slack sends the fields it holds and leaves out the three that ask Slack. Within adapter protocol version 2, additive: a module that ignores the member works as before.

## 0.17.2

### Patch Changes

- `listen-fire` stores a file a plugin module answers under a safe name on disk: `/`, `\` and control characters in its name are replaced or dropped, `.` and `..` become `file`, and a long name is cut, keeping its extension. The name the file carries is unchanged. Before this, a module could answer a file named `../../x.txt` and `listen-fire` would write it outside the file store's folder. The three packages carry no change of their own: they move with the language's one version.

## 0.17.1

### Patch Changes

- 0d158ef: A walk the engine limits stops asking a module for pages once it has the records its `LIMIT` needs, when the module reads page by page, the `LIMIT` is a number, zero or more, the edge declares no count, and the `ORDER BY` is absent or a plain field of the records walked to that is the edge's declared natural order (the edge is described and leads to one type of record) on a field declared a number that is never absent. The records answered do not change; a failure on a page the engine no longer asks for no longer fails the run. A recorded walk's trace entry (`block`) gains `pages`, the pages it read.
- f734563: Starting a run of a program that holds a deeply nested map no longer takes twice as long with each level (new in 0.17.0: 0.18 s at 16 levels, never finishing at 30). The type saved beside each variable for a parked run is left unsaved past 10,000 parts, so a resume checks the whole program text where code ahead names that value.
- abaddec: A timestamp as Postgres prints it, `2026-03-12 10:00:30+01` (an offset of hours alone), is read as the instant it names, the same as `2026-03-12T10:00:30+01:00`. It was read as its date and nothing else, so `DateTime.parse` answered midnight and a sort, a total or a comparison found no instant in it.
- 1c355df: `type` names any type, as TypeScript's alias does (`type Score = <number | null>`, then `<Score[]>`), and a list whose members may be absent is written `<(number | null)[]>`. Such a list no longer fits `<number[]>` in a typed variable, an argument or a `return`: declare `<(number | null)[]>`, or keep the members that are present with `filter(xs, (x) => x != null)`. `| null` now follows a record type written out and a union of records, and written choices go in place, `s: <"Seed" | "Series A"> = …`. The parsed program gains a `nullable` and a `choices` kind of written type, `nullable` on a union, and `type` on a `type` declaration that names anything but written choices.
- 9c6145f: A program may handle a write a system refused: `write deal { Stage: "Closed" } else (why) { … }` runs the block instead of failing the run, when the module refused with a kind its record type declares. A module declares each record type's refusals (`refusals` on its descriptor), and the catalog snapshot gains an optional `refusals`, which a 0.17.0 reader refuses. A host copies the module's code into `detail.code` and its refusal into `detail.refusal`; the TypeScript host does that in process and over the wire, and reads `refusedBy` on the engine's failure `MOVENG_WRITE_REFUSAL_UNDECLARED` (a handler is written and the module refused with a kind its type never declared), which `MovementEngineErrorCode` now lists and whose `cause` is the refused call's error. A handled refusal is a `write` trace entry with `outcome: 'failed'` and the optional `refused` kind, at every recording option. Also in this release: a field compared with a written text narrows a value that is one of several records (`if (r.Kind == "Hold") { r.Rule }`), and a comparison that can never be true is refused (`MOV_ENUM_UNKNOWN_VALUE`).
  
  The parsed program gains `refused` on a write (a `RefusalHandler`: the bound `name`, its `nameSpan` and the handler's `body`), and the catalog types gain `refusals` (a `RefusalSchema` per kind: `kind`, `description`, `fields`). A field read off a parenthesised value is the `field` expression the parsed program already had, so it adds no member. The description's legend gains a clause, `refuses K { fields } a write of the record may be refused as K`, which changes the first line of every authoring digest.

## 0.17.0

### Minor Changes

- ab76c34: The engine's logger reads no `process` where there is none: a module built as a WebAssembly component loads it, and its host takes the lines. The core needs Node 24.20 or later (`>=24.20.0 <25`), a break this release makes, with the new key (the CHANGELOG): the toolchain and its tests run on Node 24 only. This release carries `@listen-fire/module-runtime`'s patch (`Queue` without Node's `EventEmitter`).
- 698af9b: The `fire` statement, and `fire` as a reserved word (a binding, parameter, alias, import or function called `fire` is refused, which a 0.16 program may have): `fire Name(arguments)` starts a new run of a top level function on the text the project holds now, and the firing run carries on. Four checker codes (`MOV_FIRE_NOT_FUNCTION`, `MOV_FIRE_NOT_TOP_LEVEL`, `MOV_FIRE_CLOSURE_ARG`, `MOV_FIRE_OUTSIDE_FUNCTION`) and four engine failure codes (`MOVENG_FIRE_CAP`, `MOVENG_FIRE_MISSING`, `MOVENG_FIRE_MISFIT`, `MOVENG_FIRE_UNSERVED`). The host families gain the optional `runs` family with the method `fire`, a run's input gains `args`, and the run trace gains the kind `fired` and moves to version 2. The committed wasm artifact carries the change.
- 980fdcd: The record before a write (`company-[:@old]->`) holds one record or none, as an edge declared so does, from 0.17.0: `was = company-[:@old]->` is the record or absent, `company-[:@old]->?.Stage` reads its field, and `company-[:@old]->.Stage` is refused (`MOV_ABSENT_REQUIRED`). A walk off a write's or a match's handle is counted by its edges. A pick by position off one record (`was[0]`) is refused (`MOV_AT_RECORD_KEY`): it was always absent. See the 0.17 guide, section 19.
- 96e94a2: The checker refuses plain text written where an option with fixed choices is taken (`MOV_ENUM_PLAIN_TEXT`) or where a date is taken (`MOV_DATE_PLAIN_TEXT`, naming `Date.parse`), from 0.17.0. A written choice, a conditional of written choices, an option whose choices are all among the field's and a written date stay accepted. An unannotated extracted field written into an option is refused at the node (`MOV_EXTRACT_NEEDS_ANNOTATION`). See the 0.17 guide, section 15.
- 4f2cd79: A variable declares its type as a parameter does, or borrows a field's by path (`s: <crm-[:Company]->.Stage> = flag ? "Seed" : "Series A"`); a value that does not fit is `MOV_BINDING_TYPE`, and the name has the declared type. A closure inside an expression declares its return type (`map(xs, (x): <Thesis> => …)`). Written choices fit a typed variable, an argument and a declared return as they fit a field; plain text there is `MOV_ENUM_PLAIN_TEXT` or `MOV_DATE_PLAIN_TEXT`. A parameter, a return and a typed variable may say the value may be absent, `<number | null>` or `<crm-[:Companies]-> | null>`; a written `null` under a type that cannot be absent, a record type included, is refused naming that remedy and `x ?? …`. The AST's `assign` statement gains an optional `type`, a type reference an optional `field` and an optional `nullable`, and the expression tree's closure an optional `returns`. See the 0.17 guide, section 15. An option holding a choice the field lacks is refused naming the choice (`MOV_ENUM_UNKNOWN_VALUE`), and a number written into an option is refused (`MOV_WRITE_FIELD_TYPE`). A written text that is no choice is `MOV_ENUM_UNKNOWN_VALUE` in a conditional, a fallback or a list as alone; `MOV_DATE_PLAIN_TEXT` names `DateTime.toDate` beside `Date.parse`; an extracted field annotated `<text>` into an option is `MOV_EXTRACT_TYPE_CONFLICT`, naming the field's type to borrow.
- a77b0ab: 0.17.0, a new compatibility key: every built in function is named for the type it works on (`Number.sum`, `Date.earliest`, `Number.toText`, and the old names refused with their rewrites), `ai(…)` is removed, an edge says how many records it holds (the engine fails a run where a module answers otherwise), a read over many is a list for none and for one record, a list is refused where one value is taken and in text and as a condition or a fallback, a call after a dot is refused, a name called `fire` or by another statement word is refused, `CONTAINS` is retired for `List.includes` and `Text.includes`, and so is every `IN` inside a walk's brackets but a field of the record against a list, a list field the catalog does not mark possibly absent reads as `[]`, `x?.F` through a record that may be absent may itself be absent, `listen-fire upgrade` writes unasked only the rewrites that mean exactly the same, `first` and `last` over a walk in no order are refused, `...` of one value is refused, and the `fire` statement is added. A pin of `0.16.x` is refused by name ("validate it under 0.17.0 and upgrade it"). The catalog gains the optional `holds` on an edge and `fieldFunctions` on a writable root, and a module's reference gains `neverEmpty`. The wasm artifacts are rebuilt. The guide is `docs/language/migrating-to-0.17.md`.
- 2594aab: The checker refuses a field read off a date, a date and time or a file, or off a list of them, from 0.17.0, as one off text is (`MOV_TEXT_HAS_NO_FIELDS`): `d.Year` with `d` a date checked clean and was untyped. A field read off a list of lists of text or numbers, or off text held in a record's or a map's member, is refused the same way. A field read across records and one off a JSON value stay accepted. See the 0.17 guide, section 16.

### Patch Changes

- 5afce5c: `run` is a name like any other: `run = 5` binds, and a line that begins with `run` gets the parser's error for any unknown statement, where it got its own message pointing at listens.

## 0.16.5

### Patch Changes

- dda40fb: The describing query (`describeCatalog`, `describeAddress`) marks an edge `u` when a record it lands on can be changed in place: its module updates in place (`supportsInPlaceUpdate`) and the type has fields a write gives, in `writableRoots`, `createShapes` or `updateShapes`. A type its module changes but never creates read as read only (`-[:Theme]-> Theme [r fires]`); it is `-[:Theme]-> Theme [r u fires]`. Marks run `r w u fires`. Each edge gains `update` (that flag) and `spelledName` (its name as a program writes it, `` `Seen By` ``); `write` still means a write along it creates. The legend reads `plain edges read; [r w u fires] read, create, change in place, listen; ! required, * identifying, ~ read only`. The committed wasm artifact carries the change.
- 89df8b3: A listen can declare the function it fires as a block (`listen to events-[s:Scrolls]-> fire Name { … }`): the parser lowers it to a function `Name` of one parameter, the last hop's binder, typed by what lands (or by the landing type `<T>` the listen states). A block with no `fire Name` is a parse error that shows the form. The AST marks the listen `inline` and the function `listenHandler`. `a ?? b` is `coalesce(a, b)`: the expression tree keeps it as the binary operator `??`, and mixing it with `||` or `&&` unparenthesised is a parse error. One checker code is new: `MOV_LISTEN_HANDLER_CALLED`. The committed wasm artifact carries the change.
- 0a2ec2b: An instance schema gains `updateShapes`: the fields an update in place (`write t { … }`) takes on a type its module updates but never creates. The checker held such an update to nothing, so a wrong enum option, an unknown field or a value its field's type refuses checked clean and failed at run time; it now holds it to the type's fields (`MOV_ENUM_UNKNOWN_VALUE`, `MOV_WRITE_UNKNOWN_FIELD`, `MOV_WRITE_FIELD_TYPE`). An update of a type created only along an edge (its shape in `createShapes`) is held to its fields too; it was unchecked the same way. Creating the update-only type is still refused (`MOV_WRITE_READ_ONLY_EDGE`): `writableRoots` and `createShapes` still say what may be created, and the three registries are disjoint. The catalog snapshot stays version 3. The committed wasm artifact carries the checker change at release. A number or boolean literal written into an enum field is checked by its text form, as a string literal is (`Accent: 5` is `MOV_ENUM_UNKNOWN_VALUE`; `Rating: 3` into an enum of `"1"`, `"2"`, `"3"` checks clean); a number-typed variable is still not refused.

## 0.16.4

### Patch Changes

- d803b27: A recorded write into a graph the run built names it (`into: { name, path }`, from `places` on), and at `values` a collection function's parameters (`e` in `map(xs, (e) => { … })`) are recorded at each member, as a walk's names are. From `places` on, a collection built-in (`map`, `filter`, `reduce`, `List.groupBy`, `List.keyBy`, `sort`) counts its members as a walk counts its landings: a `block` with its name as `root`, `positions` and `recorded`, so a reader knows how many members ran past the 20 the trace follows. The trace stays version 1. The committed wasm artifact carries the engine change.

## 0.16.3

### Patch Changes

- a997320: At the `values` recording level, a recorded run names what it was handed: the function its listen fired with its argument, the names a block's head binds at each iteration, and a connected system's record as the fields its type declares readable (it was `unrecorded`). The trace stays version 1. The committed wasm artifact carries the engine change.

## 0.16.2

### Patch Changes

- 9377d5b: A host can ask a run's trace to record each step (`recording` on the run's input). Absent, the trace is exactly today's. `none` keeps today's kinds without their data members; `places` adds each step's file, line and address and the new kinds (`recording`, `statement`, `assign`, `call`, `return`, `write`, `failure`, `parked`, `values_left_out`); `values` adds what each step set or saw, capped. The committed wasm artifacts carry the engine and parser changes behind it. `listen-fire run --record <none|places|values>` records a run, and `listen-fire runs show` prints each recorded step at its file and line.

## 0.16.1

### Patch Changes

- c017316: The check answer lists each walk a function makes from a connection (`walks`): the function, the connection and its module, where it is written, whether it is a wait, and each hop as a listen plan's (its edge, the record types it leaves and lands on, its alias and its WHERE whole). A walk inside `exists(…)`, a call's argument, a hop's WHERE or a closure is listed; text in a string never is. `functionWalksOf(answer)` (`@listen-fire/engine`) reads them, typed by `FunctionWalk` and `WalkHop` (`@listen-fire/engine-contracts`); with `isPurePredicate` a host tells whether the engine hands a hop's WHERE to the module.
- 1932ab7: The checker narrows a field that may be absent where TypeScript does. A test through optional chaining (`t?.Score != null`, `exists(t?.Score)`) proves the field as well as the record it is read off. A call to the right of a test (`a != null && f(a.Name)`, `a == null || f(a.Name)`, a conditional's arm) is checked under what the test proved, and so is an index read in an `if` condition (`l[0] != null && l[0].Name == "x"`). A test proves a path (`c.Previous.Stage != null`), past records held in fields and through a name a held record is bound to (`a = c.Previous`).
- f944c5c: The built-ins reference says what `Text.includes` and `CONTAINS` do: letter case counts, as in JavaScript's `includes`. To ignore case, lower both sides.
- 7af27d8: `isPurePredicate` and the `Expression` type are exported from the package's main entry: a host tells by it whether the engine hands a hop's WHERE to the module (it does only when the WHERE calls no function and walks no edge).
- 6aa3037: A listen can fire a function the listening file imports (`import { frog } from "lib/frog"`, then `listen to … fire frog`). Such a listen checked clean, but every run of it failed `MOVENG_NOT_FOUND`. The engine now runs the function its import binds, in its library's scope, an aliased import (`{ frog as f }`, fired as `f`) by its local name. The check stamps the waits off the function's parameter in its library, and `triggerAwaitsOf` reads them there when it is handed the check's `link` (a new optional input).
- 4a2026c: The listen judge no longer fires a listen whose earlier hop is filtered by a WHERE the arrival does not carry the record for (a hop its plan marks `resolved` that `carries` does not name). Only the host can judge that hop, by listing its members and keeping the arrivals under those that match. An arrival is now judged on such a plan only when its host says it did that (`scoped: true` on the judge's arrival; `listenFires` takes it as `delivery.scoped`). Without it, the verdict is `{ undecided }` where it was `{ fires: true }` for every member alike. listen-fire scopes arrivals itself and is unchanged; the embed kit already refuses such a listen at save.
- d6f5bfb: A source that does not parse is refused at its line and column, as data. The Rust checker's refusal carries `loc` (`{ error: { message, loc: { line, col } } }` from the artifact), `RustCheckRefused` has `loc` (absent for a snapshot that does not load), and the engine's `MOVENG_PARSE` from `parsePinned` and `checkPinnedInRust` carries `{ loc }` as its details. It is still a refusal, and its message is unchanged.

## 0.16.0

### Minor Changes

- Release 0.16.0, a new compatibility key: brands, pure host functions in a listen's filter and a wait's `WHERE`, the judge asking the host for their answers, and who acted as a claim in place of `Actor`. The language's changelog (`CHANGELOG.md`) carries the entry and `docs/language/migrating-to-0.16.md` the guide from 0.15.

## 0.15.3

No changes in this release.

## 0.15.2

### Patch Changes

- 430fec9: The engine's artifact carries the deep-recursion fix. A run that goes deeper than the WASM engine's stack holds ends with `CallDepthExceeded` (`MOVENG_CALL_DEPTH`, `stackRanOut: true`, its message saying the engine's stack ran out) where it crashed before, on the engine's own check or, when V8's stack runs out first, by the host. `movement-lang` exports `EngineStackRanOut`, what an engine segment throws for the second. The shadow stack goes from 2 MiB to 3 MiB, so whatever fitted before still does.
  
  A value nested past 3,000 levels is refused as it crosses to the host, by name. This ships in a patch and not under a new compatibility key: the rule about a tightened engine rule does not apply, since the cap refuses only what crashed before.
- 125360f: Checking a movement of nested closures no longer doubles in time with each level: forty nested `map` closures, near the grammar's nesting limit, check in under a second, where twenty took a minute. Which programs are accepted and every diagnostic are unchanged.
- c6f4821: Runners sharing a secrets module share each webhook: registering never replaces or narrows it, and the last holder to leave removes it. A call to a secrets module now fails after 60 s (`LF_SECRETS_CALL_TIMEOUT_MS`) instead of freezing the process, and a token refresh keeps a rotated token when only `webhook_holders` moved during it.
- c13588e: `MOV_UNKNOWN_POSITION` on a parameter type names the address to write where the catalog says which one it is: a longer walk names the record it lands on (`<chat-[:File]->>`), and a hop naming a position a connection with only one no longer has names that one. `listen-fire upgrade` lists it and applies it only with `--all`.
- e38722c: `listen-fire upgrade` settles a project in one call: a library's rewrite clears what its importers reported, where a second call was needed before.

## 0.15.1

### Patch Changes

- b2a12ef: `listen-fire example` answers two more things: listening for a Stripe failed payment and reading its invoice, and calling an MCP tool and reading its answer.

## 0.15.0

### Minor Changes

- fa0d26d: `Dict.keys(d)`, `Dict.values(d)` and `Dict.entries(d)` list a dict (a `List.groupBy` or `List.keyBy` answer, or a `{ … }` literal), in no order, and `List.distinct(list)` answers each plain value once, in the order they first appear. The wasm carries them, and the standard library table names the new `dict` parameter type. The handbook's `patterns#group-and-count` groups one level with `List.groupBy` and `sort(Dict.keys(by))`, and keeps the run's own graph for grouping deeper than one level; the expressions chapter and the reference name the four functions, and the reference lists `Dict` among the words that can't be names.
  
  `Date.daysBetween(from, to)` answers the whole calendar days from one date to another, negative when `to` is the earlier; a datetime counts as the calendar date written at its start, read exactly as `Date.addDays` reads it. It is `number | absent` when either argument may be absent or is text. The wasm carries it; the builtins, expressions and reference chapters name it, and the micro examples answer "days between two dates" with it.
- 2efc8c2: 0.15.0, a new compatibility key: a word an expression reads as itself is never a name, `coalesce` is typed as `a ?? b`, a `List.groupBy` or `List.keyBy` key that may be absent is refused, `first`, `[0]`, `Text.join` and `reduce` over the records an unordered walk's block answers, or over a list literal spreading them, are refused, a built-in inside walk brackets is spelled as outside them (`LENGTH` of a list there as `count(xs)`), and a built-in that can answer nothing (given a value that may be absent, text it may read no date from, or a pattern or money figure that may not match) types its answer `T | absent`. The engine package's schema projection types a field a record may not hold (`mayBeAbsent`) as `T | null` where it is read and `T` where it is written. A pin of `0.14.x` is refused by name ("validate it under 0.15.0 and upgrade it"). The wasm artifacts are rebuilt.

## 0.14.2

### Patch Changes

- The listen judge reads a listed hop's record from the arrival when the plan says the edge carries it, finding a carried parent by its record type.

## 0.14.1

No changes in this release.

## 0.14.0

### Minor Changes

- 0.14.0, a new compatibility key: a field is never read through a value that may be missing (`?.`), a walk off a union lands on one of its members (`is` narrows it), `lazy` and the loop guard slot are retired. See docs/language/migrating-to-0.14.md.

## 0.13.1

### Patch Changes

- 83543ba: `connect` names the adapter and the credential itself (``gh = connect `@lf/github` using my_github``, `crm = connect #acme_crm using acme` for a module that is no package), with no `import … from adapters` or `from credentials`; the import form is deprecated and still checks under a `0.13` pin. The wasm checks the new form; the handbook, the modules' examples and the authoring MCP's guidance show only it, and the handbook's programs listen to the `manual` and `cron` units by name rather than connecting them.
  
  `@listen-fire/embed`: a module the host registers from a package (`modules: [{ module: slackModule, package: "@lf/slack" }]`) is connected by that package's name, as on every host; the host's own modules are connected as `#` and their adapter type.

## 0.12.13

### Patch Changes

- The command is now `listen-fire`, no longer `lf`: every message, hint, description and handbook page that tells someone what to run names `listen-fire` (for example `listen-fire connect s3_files`, `listen-fire credential add --module webhook <name>`). Module names (`@lf/…`), `lf.yaml`, `.lf/` and `LF_*` variables are unchanged.

## 0.12.12

No changes in this release.

## 0.12.11

No changes in this release.

## 0.12.10

No changes in this release.

## 0.12.9

No changes in this release.

## 0.12.8

No changes in this release.

## 0.12.7

No changes in this release.

## 0.12.6

### Patch Changes

- Adapter protocol 2.N: a module states the protocol minor it uses (`protocolMinor` on its manifest), and lf and the engine speak 2.0–2.2 and refuse a module outside that range by name. lf checks a slot module's protocol at start, so a slot module must answer `manifest` before anything else.
