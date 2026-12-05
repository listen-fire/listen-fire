# @listen-fire/movement-lang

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
