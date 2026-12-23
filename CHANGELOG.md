# Changelog

Every pull request that changes what an author writes, or what a `listen-fire` user sees, adds a line under
Unreleased in the same pull request. Tagging a release moves the Unreleased entries under a heading
for the new version, with the date. When a new minor line is cut, move the previous minor's sections
(with their link references) into `docs/changelog/v0.N.md` and list it under Earlier releases.

This file is the language's changelog: the core (the parser, checker, language and engine crates, `listen-fire`, and the `movement-lang`, `engine` and `engine-contracts` packages, which share the language's one version). Every other package (the modules, `module-kit`, `module-runtime`, the helpers) and the `module-wire` and `module-kit` crates keep a `CHANGELOG.md` of their own from 0.12.6; their earlier entries are here.

This file is shared history. Up to the split into two repositories (0.12.0) it was one file for two
audiences, an operator running a self-hosted installation and an author writing automations in the
movement language, and both repositories keep it in full. From the split on, this repository's
Unreleased section takes only the language's entries (constructs, the checker, the engine, `listen-fire`,
modules, the docs); the platform's entries live in `lf-platform`'s `CHANGELOG.md`. This repository
is versioned by its release; the entry for a break names the release that introduces it and which older pins it no longer reads.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions are the git tags
named in [`RELEASING.md`](RELEASING.md).

## [Unreleased]

<!-- add merged PRs here -->

## [0.18.1] - Unreleased

A patch of the 0.18 key. A text written between double quotes in a statement is read the way a string literal is, so a text choice can hold a double quote or a backslash. And `listen-fire connect` no longer drops `--base-url` for a module that fills a role. **Which pins it reads:** `0.18.x`, as 0.18.0 did. It drops no pins. It holds narrow breaks, shipped in a patch while few programs use the language; each is listed under Changed with who it affects and what to do. Four change what a program means or whether it checks: five places read a backslash in a quoted text differently, which no check warns about (no `.mvt` file in this repository holds a backslash in any of them); a plugin's argument is checked exactly as a function's argument is, so a call that checked with a warning in 0.18.0 is now refused; a record written in a branch of a conditional or of `??` is refused for a key its type does not name, as one written in place is; and a record that shares no key with a declared record whose keys are all optional is refused.

### Changed

- **Node above 24.** Every package says `engines.node` `>=24.20.0`, with no upper limit, so npm and pnpm no longer warn on Node 26. `listen-fire` holds a listed Node module to the lowest Node its range names and ignores an upper limit, so a module published with `>=24.20.0 <25` is added and started on Node 26 without a new release; one whose range starts above the machine's Node is still refused (`NODE_MODULE_NODE_MISSING`). A lock written by 0.18.0 verifies as before. The engine, language and embedded host tests run on Node 26 in CI. Nothing that ran on Node 24 changes.
- **Narrow break, from 0.18.1: a process module asks the models door only when it declares `models`.** Who is affected: a module that listen-fire starts as a process (an adapter, a plugin or a judge) and asks the host's models door, which is what `ctx.models` does, without declaring `models`. What it sees: the ask is answered 403 `capability_not_lent`, and the module's error reads `<name> asked for a model but does not declare models in lf.capabilities. (MODULE_CAPABILITY_NOT_LENT)`. Where each kind of module declares it:
  - A module you wrote in `externals/<name>/lf-external.yaml` (a `command` or a `module`): add `capabilities: [models]` to that file.
  - A module added by address that runs as a component: its package's `lf.capabilities`, which listen-fire reads from the manifest its publisher published. This release changes nothing for it.
  - A Node module installed from the list, which fills a role such as the judge: the file its package ships to start it, which only its publisher can change. If it asks without declaring, ask the publisher for a new version that does. Until then, either stay on 0.18.0, or fill the role from an `lf-external.yaml` of your own (`kind: core`, `slot` the role, `command: [node, <that start file>]`, `capabilities: [models]`).
  A module that never asks is not changed. Each process listen-fire starts now gets a `LF_HOST_TOKEN` of its own, and a token this listen-fire never made is refused 401 `unauthorized` at the models, OCR, records and plugins doors, where 0.18.0 took one token from every process. A token stays good until the listen-fire process that made it exits. A plugin that declares nothing no longer holds a project to a connected models module. A file with `capabilities:` reads on 0.18.0 as nothing, and 0.18.0 answers as before. Modules that share the Node host (marked `trusted`) are told apart by the name the host filed them under; the module kit now writes that name, and a kit from 0.18.0 serving the shared host writes the package's slug, so an adapter there that answers to its package's hyphenated name is refused by that slug until the kit is updated.
- **Narrow break, from 0.18.1: a quoted text in a statement is read through the escape rule a string literal uses.** The rule: `\"` is a double quote, `\\` is a backslash, `\n` is a newline, `\t` is a tab, `\r` is a return, and a backslash before any other character is that character. Before, five places kept the backslashes in the text as written. A program that wrote a backslash inside one of them and relied on it staying now has the character it escapes. A program with none is not changed.
  - A text choice in a type: `<"6\" nails">` is the choice `6" nails`. It was the text `6\" nails`, backslash included, so a literal `"6\" nails"` written against it was refused (`MOV_ENUM_UNKNOWN_VALUE`), and an extraction or a `fire` could never match the value.
  - An import path: `import { A } from "./a\nb.mvt"` names a file whose name holds a newline. It named a file whose name holds a backslash and an `n`.
  - A brand's name: `Brand<"claim:a\\b">` is the claim `claim:a\b` with one backslash. It was `claim:a\\b` with two, so it matched a module claim of that spelling and no longer does.
  - A listen's alias: `listen as "a\q"` is the alias `aq`. Two listens of one movement written `as "aq"` and `as "a\q"` were two aliases, and are now one name twice (`LISTEN_ALIAS_DUPLICATE`).
  - An extract's tier: `extract "qu\ick" from [...]` is the tier `quick`. It was the text `qu\ick`, which no tier is, so the check refused it.
- **Narrow break, from 0.18.1: a plugin's argument is checked exactly as a function's argument is.** From 0.12 to 0.18.0 a plugin's argument of another type than the plugin declares was a warning (`MOV_CALL_ARG_TYPE`), and its text printed both whole types. Now one check judges a plugin's argument and a function's: the same code, an error, and the same words but for the callee's name, wherever the call is written (a plain call, a `through [ … ]` stage, a listen's filter, a wait's WHERE). A program that checked with the warning no longer checks.
  - A record's member of the wrong type, a missing member and an unknown member each name the key.
  - An input taken by position is named `(argument 2)`. An input the plugin does not take by position is a member of its settings record, and is held as a member that may be left out of a function's record parameter (`function f(o: <{ context?: text }>)`): a value that may be absent, and `null`, are accepted there, and a wrong type reads `'research' expects { context?: text, questions?: text } (in its settings), and its key 'context' takes text, but the value given for it is number`.
  - A value that may be absent, handed to an input taken by position, is refused: `… but this argument may be absent — fill it first ('x ?? …')`. Inside a listen's filter or a wait's WHERE that refusal was `MOV_ABSENT_REQUIRED`, with its own text ("Test it first"); it is now `MOV_CALL_ARG_TYPE`, the code a function's call always gave.
  - Plain text handed to a plugin input that takes a branded set of choices was `MOV_BRAND_REQUIRED`. It is now `MOV_ENUM_PLAIN_TEXT`, the code a function's call always gave for plain text where choices are taken. Codes keep their names across releases; this call now reports the code a function's call reports.
  - A choice written in place (`r.allows("read")` for an input that takes `"read" | "write"`) is accepted inside a listen's filter and a wait's WHERE, as it is in a plain call. Inside a filter, 0.18.0 warned about it.
  - A list whose members may be absent, handed to an input that declares a list whose members never are, is refused, at the top level and inside a record's member: `… but a member of this argument may be absent — declare <(number | null)[]>, or keep the members that are present: 'filter(xs, (x) => x != null)'`. In 0.18.0 it was taken. Who is affected: a program that hands a plugin a list built from fields that may be absent, such as `[c.phone, c.mobile]`. What to do: keep the members that are present (`filter(xs, (x) => x != null)`), or, if the plugin takes absent members, its publisher declares its input as a list whose members may be absent. A write's field still takes such a list, as in 0.18.0.

  Who is affected: a call that hands a plugin a value of a type the plugin does not declare. Why: a plugin is called as a function is, so its mistakes read as a function's. What to do: pass a value of the declared type, filling a value that may be absent first (`x ?? …`). A value of another type than the one declared is told in the function's words alone, and that check refuses all a module cannot read of a declared value type: a record held inside a value, a file inside a value or below the whole of a file, a value whose type is not known that may be a record value where text is taken. A plugin's own refusals are for a write or a node written in place, and for a record or a file inside a value handed to structured data. So a record value handed where text is declared, `research({ context: s })`, is `MOV_CALL_ARG_TYPE` `'research' expects text for 'name' (argument 1), but this argument is { context: text }`, where 0.18.0 said `MOV_CALL_ARG_MAYBE_RECORD` `… and this is { context: text } — a record, not text, as in TypeScript …`; a record handed where a value is declared reads `'score' expects number for 'n' (argument 1), but this argument is company`, where it read `'score' takes number for 'n', and this is a record — pass one of its fields ('n: r.website')`; and a value holding a file where text or a file is declared (`tag({ a: f })`, `ocr([f])`) reads `… but this argument is { a: file }` and `… but this argument is file[]`. An input with no declared type takes any value, as before. One declared `json` takes what a function's `<json>` parameter takes, and a record whose fields the program holds, sent as its fields (below).
- **Narrow break, from 0.18.1: a plugin's input of structured data refuses a value that may be absent, as a function's `<json>` parameter does.** Who is affected: a program that hands a plugin's required `json` input a value that may be absent, such as a field declared `<number | null>`, or a record that may be absent, such as a parameter `r: <Entry | null>` of a declared node `Entry`. 0.18.0 took both, the record as its fields. What it sees: `MOV_CALL_ARG_TYPE`, `'post' expects json for 'data' (argument 1), but this argument may be absent — fill it first ('x ?? …')`. What to do: fill it first (`x ?? …`), or test it first. `null` written in place is still taken, as a function's `<json>` takes it. A record whose fields the program holds, and that is always there, is still taken by structured data and sent as its fields, whether it is handed by position or as a key of the settings record.
- **Narrow break, from 0.18.1: a call that hands back nothing is no argument for a function either.** Who is affected: a program that hands a function of the program the result of a call that hands back nothing, such as `f(g())` where `g` has no `return`. 0.18.0 took it for a function and refused it for a plugin. What it sees: `MOV_CALL_RETURNS_NOTHING`, `'g' returns nothing, so there is no value to bind — a call's value is what it returns. Add a 'return' to 'g', or call it as a statement.`, as TypeScript refuses a `void` for a typed parameter. What to do: add a `return` to `g`, or call `g` on a line of its own and hand `f` the value you mean.
- **Narrow break, from 0.18.1: a list operation hands each member to a value typed as a function by that type's declared parameters, as a call of it does.** Who is affected: a program that hands `map`, `filter` or another list operation a name whose function type is declared, such as a parameter `g: <(d: <json>) => <text>>`, where a member does not fit the declared parameter. 0.18.0 checked `g(c)` against `<json>` but took `map(cs, g)` without a word. What it sees: `MOV_CALL_ARG_TYPE`, `'g' expects json for 'd' (argument 1), but each member 'map' hands it is Company`, the words a function declared with a name gets there. What to do: hand members of the declared type, or declare the parameter type the function takes.
- **Narrow break, from 0.18.1: a function that waits, reached through a name, is refused inside an expression as its direct call is.** Who is affected: a program that binds a function that waits to a name (`f = slow`, where `slow` has an `await`, or a closure that waits bound again to another name) and calls it inside an expression, such as `x = f(u) == "a"`. 0.18.0 took it, though it refused `slow(u) == "a"` and a plugin that waits held in a name. What it sees: `MOV_NESTED_CALL_SUSPENDS`, `` 'f' may wait ('await'), and a wait parks the run where it is written — inside an expression there is no place to come back to. Call it on its own line and use the name: `answer = f(…)` ``. What to do: call it on its own line (`answer = f(u)`) and use the name. A value whose function type is only declared, such as a function's answer typed `<(u: <text>) => <text>>`, is taken as before: a declared function type says nothing about waiting.
- **Narrow break, from 0.18.1: a record or list written in a branch is refused for a key its declared type does not name, as one written in place is.** A branch is either side of a conditional (`c ? a : b`, an `if` used as a value) and either side of `??`. 0.18.0 took it:

  ```
  function f(v: <{ at: { qty: number } }>): <number> { return 1 }
  function g(m: <{ qty: number } | null>): <number> { return f({ at: m ?? { qty: 1, qtty: 2 } }) }
  ```

  Now the call is refused (`MOV_CALL_ARG_TYPE`): `… and the record at '.at' in this argument has no key 'qtty' — did you mean 'qty'?`. Who is affected: a program that writes, in a branch, a record with a key the place it reaches does not declare. What to do: drop the key, or declare it in the type. A branch that is a name or a call is judged by its type, as before.
- **Narrow break, from 0.18.1: a record that shares no key with a declared record whose keys are all optional is refused.** TypeScript refuses it too (its weak type check). 0.18.0 took it:

  ```
  function f(v: <{ a?: number }>): <number> {
    return 1
  }
  function g(): <number> {
    x = { b: 1 }
    return f(x)
  }
  ```

  Now the call is refused (`MOV_CALL_ARG_TYPE`): `… but this argument has none of its keys: it names only the key 'a', which may be left out, and this argument has the key 'b'`. The same holds wherever a record is handed to a declared record: a function's or a plugin's argument, a member of a plugin's settings, a `return`, a typed variable, and a record inside a record or a list. An empty record (`{}`) still fits, and so does a record that shares one key. A declared record with a required key, or with no keys, is not changed. Who is affected: a program that hands such a type a record none of whose keys it declares. What to do: give the record a key the type declares, or declare its keys in the type.
- **Narrow break, from 0.18.1: a key read off a value that is one of several records is read off each of them, as TypeScript reads it.** Such a value comes from a conditional of record values (`x = n > 1 ? { a: 1 } : { a: 1, b: 2 }`), or is a member of a list of records whose fields share no one type (`[{ a: 1 }, { a: 1, b: 2 }, { a: 3, c: "t" }]`). 0.18.0 gave the read no type, so it was taken wherever it went. Now a key every record has reads as their types together (`x.a` is `number`). A key some record lacks may be absent, as a key read off a record whose keys are not known is. A key no record has is refused, as for one record (`MOV_DICT_UNKNOWN_KEY`). Who is affected, in two ways:
  - A program that reads a key some record lacks and hands it where a value must be there, such as `y: <number> = x.b`. What it sees: `MOV_BINDING_TYPE`, `'y' is declared number, but this may be absent — fill it first ('x ?? …') …`, or the refusal of the place it is handed to. What to do: fill it (`x.b ?? 0`), or test it first (`if (b == null) { … }`).
  - A program that reads a key no record has, even one it fills: `x = c ? { a: 1 } : { b: 2 }` then `y = x.z ?? 0`, or `map(xs, (x) => x.z ?? 0)` over a list of such records. 0.18.0 ran it, the read being `null` and filled. What it sees: `MOV_DICT_UNKNOWN_KEY`, `this dict has no key "z" — it was written with: "a", "b". Did you mean "a"?`. What to do: drop the read, or give a record the key.
- **Narrow break, from 0.18.1: a list of records whose keys differ holds each record's type, as TypeScript reads it.** `xs = [{ a: 1 }, { a: 1, b: 2 }]` is a list of `{ a: number } | { a: number, b: number }`. 0.18.0 made it a map of numbers, which knows none of its keys. So a key is read off each member as above: `map(xs, (x) => x.a)` is a list of numbers, `x.b` may be absent, and a key no member has is refused (`MOV_DICT_UNKNOWN_KEY`), where `x.z ?? 0` checked in 0.18.0. Such a list handed to a declared list of records is judged member by member: `[{ a: 1 }, { b: 2 }]` for `<{ a: number }[]>` reads `… but a member of this argument is missing the key 'a'`, where it read `… but this argument is dict(number)[]`, and `[{ sku: "a" }, { sku: "b", note: "x" }]` held in a name now fits `<{ sku: text }[]>`, as TypeScript takes it. Who is affected: a program that reads, off such a list's members, a key none of them has. What to do: drop the read, or give a member the key.
- **Narrow break, from 0.18.1: a key read with `?.` off a value that may be absent may be absent, as TypeScript types it.** With `x = n > 1 ? { b: 1 } : null`, `x?.b` is `number | null`; with `x = n > 1 ? { a: { b: 1 } } : { c: 2 }`, so is `x.a?.b`. A chain past the `?.` is absent with it: `x?.a.b` is `number | null`. 0.18.0 typed such a read as the key's type, so it was taken where a value must be there, and held `null` at run time; only a read off a call's answer was typed this way. Who is affected: a program that reads a key with `?.` off a record value that may be absent and hands it where a value must be there, such as `y: <number> = x?.b`. What it sees: `MOV_BINDING_TYPE`, `'y' is declared number, but this may be absent — fill it first ('x ?? …') …`, or the refusal of the place it is handed to. What to do: fill it (`x?.b ?? 0`), test it first (`if (b == null) { … }`), or declare the type as one that may be absent (`<number | null>`).
- **Narrow break, from 0.18.1: a key read off a value that may be a record or a value with no fields is refused, as TypeScript refuses it.** Such a value comes from a conditional (`x = n > 1 ? { a: 1 } : 5`), or is a member of a list of records and other values (`[{ a: 1 }, 5]`). 0.18.0 gave `x.a` no type and took it, and a run where `x` was `5` read nothing. Now it is refused with the code a key read off a number alone gets (`MOV_TEXT_HAS_NO_FIELDS`), naming the member, and read on as off the records. `?.` does not make it one: it forgives absence, not a number. A value of a type the checker does not know (`json`) is read untyped, as before. Who is affected: a program that reads a key off such a value, `x.a` or `x?.a`, or `map(xs, (x) => x.a)` over such a list. What it sees: `MOV_TEXT_HAS_NO_FIELDS`, `'x' may be a number, and a number has no fields — 'a' is not something it holds. Make every value 'x' may be a record, or read 'a' off the record the number came from`. What to do: make each value the conditional answers a record (`{ a: 5 }` for `5`), or read the key only in the arm that has the record.
- **Narrow break, from 0.18.1: a key read off a value that may be a record or a list of records is read off each of them.** Such a value comes from a conditional: `x = n > 1 ? { a: 1 } : [{ a: 1 }]`. The run reads `x.a` off the list for each of its records, so `x.a` is `number | number[]`: the record answers a number, and the list answers a list of numbers. 0.18.0 gave the read no type, so it was taken wherever it went, and a run that took the list arm handed a list where a number was declared. Who is affected: a program that hands such a read where one type is declared, such as `y: <number> = x.a`. What it sees: `MOV_BINDING_TYPE`, `'y' is declared number, but this is number | number[]`, or the refusal of the place it is handed to. A key neither has is refused (`MOV_DICT_UNKNOWN_KEY`). What to do: make both arms the same kind of value, one record or one list (`[{ a: 1 }]` for `{ a: 1 }`).
- **Narrow break, from 0.18.1: a check on a key read narrows that read, as TypeScript narrows it.** With `x = n > 1 ? { a: 1 } : { a: 1, b: 2 }`, `if (x.b != null) { y: <number> = x.b }` was refused (`may be absent`), and so was a check two keys deep (`x.a.b`), even off one record. Now a check on a key path off a name narrows the name along that path, in every form a check on a name narrows: the branch, the else branch, an early `return`, `&&`, `||`, `!`, a conditional, and a closure written where the check holds. The check narrows an entry at a written index too (`xs[0]?.b`), and a record that may be absent is present where its key is (`if (x?.b != null) { y: <number> = x.b }`), as TypeScript narrows them. A read through an index that is not written (`xs[i].b`) or a call's answer (`h(n).b`) is not narrowed: each call answers anew. Off a value that is one of several records, the records that lack a key along the path are no longer what the name holds, since the check rules them out. Who is affected: a program that reads, where such a check holds (its branch, the else branch of `== null`, the code after an early `return`), a key only a ruled out record has: `x = c ? { a: 1, c: 3 } : { a: 1, b: 2 }` then `if (x.b != null) { y = x.c }`. 0.18.0 took it, `x.c` being absent there at run time. What it sees: `MOV_DICT_UNKNOWN_KEY`, `this dict has no key "c" …`. What to do: drop the read, or read it outside the check.
- **Narrow break, from 0.18.1: a node the program builds is judged against a declared union of nodes.** With `node A { a: <number> }` and `node B { b: <text> }`, a parameter `<A | B>` takes a node that fits `A` or fits `B`, as TypeScript takes a value of a union. 0.18.0 took any node there, though it refused the same node against `<A>` alone. Who is affected: a program that hands such a parameter a node that fits no member, such as `node { c: 1 }`. What it sees: `MOV_NODE_ARG_SHAPE`, `'k' expects A | B for 'v' (argument 1), and it fits none of A (it has no `a`) or B (it has no `b`)`. What to do: give the node the fields of one member.
- **The adapter protocol page says a module may send a write the vendor refused again.** Inside one call, when the vendor's answer says nothing was applied, a module may wait and send the request again; it never does after a server error or a lost answer. Documentation only: no code changed.
- Messages that name a text choice, a listen's alias or an extract's tier print it as a string literal, so a value with a quote, a backslash or `${` is shown the way a program writes it. So does the alias in the `listens` command's lines. Other messages that quote a text, such as an import path or a dict key, still print it between plain quotes. Only the text of a message changes, never its code.

### Added

- **`listen-fire runs show` prints the run's cost.** A run that spent anything has a line `cost: $0.0025` after its times, the run's total in the form the cost cap's messages use, and to its first two digits that are not zero when it is too small for their four places (`$0.000049`); a run that spent nothing has none. `--json` has it as `costMicrodollars`, as before.
- **A listed Node adapter or plugin runs.** `listen-fire add` of a module the list publishes as an npm package, then `check` and `run`, start it from its install entry, as a Node module that fills a role is started. Verifying the lock runs the checks of a start without starting it; checking a program that connects the module starts it, because the program check reads its manifest. The install entry may carry `auth`, `webhook` and `capabilities`, as a settings file does; a capability listen-fire does not lend to a module of that kind is refused before it starts, `MODULE_CAPABILITY_NOT_LENT`, as a component's is.
- **A write may succeed with warnings.** A module's answer to `createRecord`, `updateRecord`, `deleteRecord`, `linkRecords` or `unlinkRecords` may carry `warnings`; each is a warning on the run (`MOVENG_WRITE_WARNING`), printed by `runs show` under the write and listed by `--json`. A `warnings` that is not a list of text keeps the write, on either host, and traces one warning saying the answer is not a list of text. There is no cap on how many warnings a write carries. A module that does not send it behaves as before.
- **`listen-fire add` and `listen-fire modules show` say when a module may ask the models role.** A component that declares `models` adds the line `It may ask your models role for answers; each call is charged to the run.` before `add` stores it, and to what `modules show` prints of an added module.
- **A Node product lends the models role to a component that declares `models`.** `@listen-fire/embed`'s `loadInstalledModules(folder, { moduleHost: { models } })`, and module-kit's `loadComponent` and `loadComponentBytes` with `moduleHost`, lend `models` to a component whose package declares it, told which module asks. Without it such a component is refused at load: `<module> declares models, and this host was given no models (moduleHost.models)`. Each answer's cost rides the call's own answer. An ask whose budget is zero or less is refused in listen-fire's words without asking the product's models. A component that declares no models loads as before.
- **A Node host charges what an adapter call spent to the run on the call's own answer.** A model ask a module makes during a step, and anything else the call charges, rides the call's answer (`cost`), failed call or not, as on listen-fire's host. `@listen-fire/embed` now charges a module's `ctx.spend` to the run whose step made the call; before, it was dropped.
- **A Node host's models door answers listen-fire's refusals in its words.** `answerModels` answers an ask whose budget is zero or less with the budget's refusal, without asking the host's models, and answers 403 `capability_not_lent` when the host's models throw `HostModelNotLent` for a module that does not declare `models`. The host's models may answer the budget's refusal themselves.
- **A Node host answers a module's model ask refused past the budget as the budget's refusal.** An adapter call whose module answered `budget_spent` (served as a process) or threw the kit's refusal (loaded in process) is answered to the engine as `budget`, in listen-fire's words, with what the call spent, so the run meets its cap as on listen-fire's host.
- **An adapter call carries the run's remaining budget** (`budget`), as a priced call does, and a host may refuse it as `budget`, which parks the run at its cap.
- **A declaring module's model ask obeys the run's budget.** While a step of a run calls an adapter or plugin that declares `models`, each ask it makes is refused once it would take the run past `maxRunCostUsd`, with the text a judge's ask gets, and the run parks at its cap. The call carries the budget in its envelope (`budget`), and the module kit passes it on with each ask. An ask made outside a step is answered and charged to no run, as before. A module built before this kit asks with no budget and is answered as before.
- **The check answer lists a program's functions with what each may do.** Asked with `functions: true`, `checkAnswerInRust` answers `functions`: each function's name, parameters and their declared types, return type, whether it is exported, and `effects`: whether it may wait, the connections it writes and those it links, those it reads, whether it calls a model or reads the clock, the functions it fires, and `complete`, false when some call's target is not known or the program has an error. A call into a function imported from another file is followed into that file; a connection or a function another file declares is listed as `path:name` (`lib/a:crm`). Each array is sorted. The story analysis's row gains `links` and `fires`; its `writes` still counts links, and its version stays 2.
- **`listen-fire check --functions` prints each function with what it may do**, as the check answer lists them, in text or in `--json` (a top level `functions` array). A last parameter a caller may leave out is printed `name?: type`, and its `--json` entry carries `optional: true`. A file with an error has no list: the text gives one line for it, `functions not listed: the file has errors`, and `--json` names it in `unlistedFiles`. The engine package's `checkAnswerInRust` takes `functions: true` too, as the language package's does. Without the flag the output and the exit code are as before. The Rust `embed` API answers the same list (`embed::functions`), and `Err` with the problems `embed::check` gives when the check has an error.
- **A module that declares `models` may ask the models role, not only a judge.** An adapter or plugin component that declares `"capabilities": ["models"]` asks through `lf:module/host-models`. The cost of an ask is charged to a run only while a step of that run is calling the module (an adapter call or a plugin call of a program). An ask made at any other time (a listen's poll, a webhook's set up, a plugin's answer to the host, a probe made by `check`) is answered and its cost is charged to no run, and listen-fire records it nowhere. A module that fills any role but the judge is still refused. The crate `listen-fire-module-component` (0.3.0) no longer refuses a models door to a component of the adapter contract, and its constant `MODELS_ONLY_TO_A_ROLE` is now `MODELS_ONLY_TO_A_DECLARING_MODULE` with the text `listen-fire lends the models role only to a module that declares the capability models`, because the host now decides who is lent a door by what it passes.
- **`runMovement` answers with what the function returned, when the call asks.** Pass `readsReturned: true` and its result carries `returned`: a boolean, a number, text or null as itself, a record as an object of its fields, a list as an array, as `listen-fire run --json` records it inside `{ value }`. The tool's run history cuts a returned value whose JSON is over 64 KiB to its size and a preview of its start, and records one nested deeper than 64 levels as its JSON text; the Node result holds the whole value, with no cut. A function that returned nothing, parked or was cancelled has no `returned`. A value the engine cannot hand back has `returnedUnwritable` instead, saying why, and the run still completes: a value with no plain form (a function), one nested more than 128 levels deep, or one that would take the segment's result past its size limit (`MOVEMENT_MAX_RESULT_BYTES`, `limits.maxResultBytes`), which the text names in bytes (the text itself is not counted against the limit, so a result that fits without the value completes). `MOVEMENT_MAX_RETURNED_DEPTH` raises the 128, to 500 at most, since the WebAssembly engine cannot write a returned value nested deeper; a setting above 500, or one that is not a positive whole number, refuses `createEmbeddedHost` and the boot checks by name, and fails a run that asks otherwise. The embedded host's `run` takes the same `readsReturned`, and only the outcomes that call hands back carry the value: what the host stores of a run never does, a run a listen fires never asks, and a run that waits and finishes on a later `tick` hands back none. `argumentOf(value)` makes the argument a function's parameter binds from a plain value. A run that does not ask sends the engine the request it sent before and gets the result it got before.
- **A plugin built with the module kit can take one record as its input, with members a call may leave out.** The kit used to flatten a record input to `json`, so `listen-fire check` could not judge a member. A record input (`type: { kind: 'record', fields: { … }, optional: ['note'] }`) now reaches the checker as a record naming its members, and a call `convert({ amount: 100, base: "PLN", target: "USD" })` is held to it as a call to a function with a record parameter is: a member of the wrong type, a member left out and an unknown key are each refused by name, while a member named in `optional` may be left out. A member may be a record, a list, a list of records, or one of several types. A list of records may be the input itself. The plugin's handler receives the record under the input's name (`config.input`), with a member the call left out as an absent key. The catalog's `dict` argument type takes `shape` for this.
  - **Narrow break, from 0.18.1: a record input is held to its members.** Before, a record input of any module was read as loose data: any members were accepted. Now every declared member is required and held to its type, a key the record does not name is refused, and a list of records is held to its records' members. A module whose plugin declares a record input, or a list of records, is affected, and so is each program that calls it with a member missing, extra or of another type: `listen-fire check` now refuses that call with `MOV_CALL_ARG_TYPE`, naming the member. To go on, mark each member a call may leave out with `optional` in the module's declaration, and correct each call the check names. No bundled module declares a record input, and nothing in this repository's examples does either, so no program here changes.

### Fixed

- **A key read off a value an expression answers is read as off a name holding it, when the value is one of several records.** `(n > 1 ? { a: 1 } : { a: 1, b: 2 }).a` was refused (`MOV_UNKNOWN_PROPERTY`, `this value answers { a: number } | { a: number, b: number }, which has no field 'a'`), though `x = …` then `x.a` was taken. Now it is `number`, and `.b` may be absent, as off the name.
- **A model call the vendor billed is counted in the run's spend when the call then fails, and against its cap at once.** An extraction whose reply was still cut off at the token ceiling after its continuations failed the run, and the cost the models module had reported was dropped. `listen-fire` now answers the engine such a failure with its cost, and the engine charges it as it charges a failed adapter call's: the run's spend includes it, and the cap counts it before the next priced call of the same segment (the stretch of a run between two waits). The run fails with the same error as before. A plugin call that fails after its module was billed goes the same way: its cost was added to the run's total but not counted by the cap until the run's next segment. A call the vendor never answered still charges nothing, and a call refused for the run's budget behaves as before. A host may answer any priced call that failed after it was billed this way ([host-families.md](docs/contracts/host-families.md), `llm.extractCall.call`); the Node host does not yet.
- **What a function does counts in its caller's effects wherever the function is named, and a call through a value that the check cannot follow leaves them `partial`.** In `map(xs, note)`, `race(note, () => { await sleep(1d) })`, `f = note` then `f(t)`, or `run(note)`, what `note` does (its writes, its links, its reads, whether it waits) was left out of the effects of the function that names it. It is now folded in, as for a call written `note(x)`, whether or not the named function is called. A call through a value whose function the check cannot see is `partial`: a parameter that holds a function, a closure written outside the function, a closure another call hands back. So, in the story analysis's row, is a function imported from another file named this way; the check answer's function list follows it into its file. This changes the story analysis's row and the effects of a fragment checked on its own (`listen_fire::fragment`): a fragment that names a function that writes, as a value or an arm, now reports the writes, where 0.18.0 reported none, so a host that refuses a fragment by its writes may refuse one it ran before.
- **The function list says a function may wait when a closure written inside it waits, whatever name the closure is called by.** `h = () => { await sleep(1d) }` then `g = h` and `g()` listed `suspends: false` and `complete: true`: the checker's own answer to "may this wait" follows a closure by the name it was bound to. The list now counts every wait written in the function's text, a closure's included, called or not. The story analysis's row and the checker's own inference are unchanged.
- **A plugin that a wait's `WHERE` calls counts in the function's effects.** The host runs it on each arrival for the function, but what it declares was left out: a plugin there that declares a write was listed as writing nothing, and one that declares no `effects` left the entry complete. Its declared effects are now folded in, and a plugin that declares none leaves the entry not complete. This changes the story analysis's row, and the effects of a fragment checked on its own (`listen_fire::fragment`), in the direction of saying more: a fragment that waits on such a `WHERE` now reports what its plugin declares. A plugin there that declares no `effects` used to count for nothing; it now makes the story analysis's row and the fragment's effects `partial`, so a host that refuses a partial fragment may now refuse one it ran before.
- **A run never fails because of what it returned.** A returned value that would take the segment's result past its size limit failed the segment with `MOVENG_LIMIT_RESULT_SIZE`, though the run's writes were done; `listen-fire run` included. Now the value is left out and the run completes: `listen-fire run` prints `returned a value listen-fire cannot record: a value that makes the result larger than its limit of N bytes can not be handed to the host`, and the run's history keeps that reason. The engine counts what it reads of the value as it goes and stops once the value alone is past the limit, so a value that holds the same list many times over (`x = [x, x]` forty times) is read no further than the limit's worth.
- **The engine writes a value for its host once, not once a level.** It wrote each list and map by copying everything under it again, so the time a deep value took grew with the square of its depth. Now each level is written once. The same writing carries every value the engine sends its host.
- **`listen-fire connect <role>=<module> --base-url <url>` stores the address.** In 0.18.0 the flag was dropped without a word for a module that fills a role: `connect models=@lf/anthropic --base-url http://127.0.0.1:8080` answered as a success, the entry held no address, and the next run sent its request, with the stored key, to the vendor. Now `--base-url` sets the module's `base_url_override`, as it sets an adapter's address, and prints the same `may reach` line. A module of a role that reaches no vendor over the web (a judge, a limiter, a built in part) refuses the flag by name and writes nothing. So does `--base-url` beside a different `--setting base_url_override=`.
- **`connect` refuses, by name, the flags a module that fills a role does not read.** `--url`, `--oauth-authorize-url`, `--server-secret`, `--webhook-secret`, `--client-id`, `--client-secret` and `--redirect-port` were dropped without a word; each now fails the command and nothing is written. A role module's settings that come from the environment refuse `--setting` and `--base-url` too, since listen-fire cannot write them.
- **`listen-fire modules show <role>=<module>` lists every setting `connect` takes for it.** It listed only the settings the module declares. It now lists `lf_tls_roots`, and `base_url_override` for the models, ocr and files roles, after them.
- **`listen-fire modules show` of a module that offers plugins prints the import line that `check` accepts.** In 0.18.0 it printed `import { pdf } from plugins`, which `check` refused (`MOV_IMPORT_UNKNOWN`). It now prints ``import { `@lf/pdf` as pdf } from plugins``, the package named in backticks and the name the program calls it by after `as`. The adapter line was already one `check` accepts, and a module that fills a role prints none, since no program names it.
- **The messages about a call's arguments offer one spelling, and `modules show` writes a plugin's settings as the record they are.** A call passes each argument by position, and a plugin takes its settings after them as one record: `pdf.render(text, { pageSize: "letter", name: "invoice.pdf" })`. In 0.18.0 the parse error for `pdf.render(text, name: "invoice.pdf")` offered a call with every argument named, and the check then refused that call (`MOV_V5_SPELLING`). The parse error, the `MOV_V5_SPELLING` text and the missing argument text (`MOV_CALL_ARG_MISSING`) now say by position, and the first two show the settings record. `listen-fire modules show` and `listen-fire catalog` list `pdf.render(text, { pageSize?, margin?, name? })`, where they listed the settings as positional arguments. A named argument was refused before and still is. Only the texts change, never the codes.
- **The docs say what a repeated webhook delivery is answered: 202, as the first was.** Getting started and the webhook module's page said a repeat delivery gets a 200 with `duplicate: true`. `listen-fire serve` answers it 202 with `{"runs":[],"duplicate":true}`, the status it answers a first delivery, and has done since the doors kept receipts. The answer stays, since a sender that retries reads any 2xx alike and the first and the repeat then look alike. Nothing runs twice.
- **A hop off a record that a WHERE narrowed to one member of its type returns what the checker types it as.** Take an organisation's `List Entries` narrowed by `WHERE le.listName == "Pipeline"`, then the step from that entry to its `Organization`, an edge the list's own type declares holds one record or none. In 0.18.0 the run read the entry as the type the `List Entries` edge lands on, which declares no edges, so the step returned a list. `pipeline-[:Organization]->?.Domain` returned `["acme.example"]`, and `Text.includes(org.Domain, "acme")` answered false with no error. Now the run reads the entry as the member the WHERE selected, as the checker does. The step returns one organisation or null, the read returns `"acme.example"`, and `Text.includes` answers true. Two things change for a program that checks clean. First, `if (org == null)` on that step now takes its branch when the entry has no organisation: in 0.18.0 the step returned an empty list, which is not null, so the branch never ran. Second, a module that breaks the count the member declares now fails the run, as it does for any counted edge: two organisations for that step, or none for an edge declared to hold exactly one. In 0.18.0 the check was skipped, since the entry was read as a type that declares no edges. To the entries the module did not stamp as the member, the tests that select the member are applied first, wherever they are written: in `WHERE le-[:Organization]->?.Domain == "acme.example" AND le.listName == "Pipeline"`, such an entry of another list is dropped by its `listName` before the step to its organisation is taken. The same holds where the list is selected by `le.listName IN ["Pipeline"]`. An entry the module stamped as the member is tested in the order written, and one stamped as another member is dropped before its `WHERE` is read. `only(...)` around the step reads the same before and after. Because the selecting test now goes first, a run asks an entry that test drops for the field the test reads, once, where it might never have asked: a module that fails or charges for that read changes the run. A host that files a narrowing with `selectedBy` (the positions of the WHERE's parts that decided the member) needs an engine of 0.18.1 or later: a 0.18.0 engine refuses a catalog that holds the member. A host on a 0.18.0 engine leaves it out, and its narrowings behave as before.
- **Where a host's narrowing of a hop's WHERE names a union of members, a step off the hop's records holds any number, as the checker types it.** The checker and the engine now take what a WHERE selects from one rule: the host's narrowing first, else the member a written text pins. In 0.18.0 the engine skipped a narrowing that names a union and read the records as the member the text pinned, so a step off one returned one record where the checker typed a list, and two records failed the run. The listen-fire host files no such narrowing; another host may.
- **`listen-fire` narrows a hop to one list only when its WHERE leaves exactly one.** Before, a `WHERE` that two or more lists pass, such as `le.listName != "Portfolio"` over three lists, narrowed the hop to the first of them, so an entry of another list reached a later part typed as that one. Now such a hop keeps the type of every list, and the check refuses a later part that reads a field only one list has, as it does for a hop with no narrowing. A program that selects one list with `==`, `IN` of one name, or a `!=` that leaves one list is unchanged. No program in this repository reads a field of one list after a test that several pass.
- **A list of records written inside a call is taken where it is right.** `conv([{ sku: "a", qty: 1 }])`, for a function or a plugin input that takes `<{ sku: text, qty: number }[]>`, was refused in words that printed the same type twice (`expects { sku: text, qty: number }[] … but this argument is { sku: text, qty: number }[]`). So was the same list given to a typed variable, or written as a member of a record argument. 0.18.0 refused it too; only a list bound to a name first was taken. Now each is accepted, and a wrong member inside the list is refused by its key: `… and a member's key 'qty' takes number, but the value given for it is text`. A record literal inside the list is refused for a key the declared record does not have, as one record is. A list bound to a name whose records leave out a key the declared record may go without (`note?: text`) is taken too; 0.18.0 refused it.
- **A record that reaches a call, a typed variable or a return through a name is not refused for a key its declared type does not name, wherever it sits.** 0.18.0 took it at the top level (`r = { x: 1, y: 2 }; f(r)` for `<{ x: number }>`) but refused it inside another value: a named record whose member holds the key, a named list whose member holds it, and a named record placed in a record written in the call (`f({ at: r })`). It refused those only because it compared a value below the top by exact equality. Now all four are taken, as TypeScript takes them. A record written in place is refused for such a key at any depth, as before: `… and the record at '.at' in this argument has no key 'y'`. A named value must still hold every key its type requires, each of a fitting type.
- **A record of plain values is taken by an input declared as an open record.** A plugin input whose type is a record with keys that are data (`{ kind: 'dict', of: 'json' }` with no `shape`, which the 0.18.0 module kit declares for a record input) refused `f({ a: 1, b: n })`, written in the call or bound to a name. 0.18.0 warned of it, and the plugin argument check under Changed made it an error. Now a record of plain values, and of records and lists of them, is accepted there, in a plain call, a settings record and a listen's filter, as a function's `<json>` parameter accepts it. A file, or a record of a connection, is still refused.
- **`listen-fire run <file name>` says which function the file's manual listen fires.** In 0.18.0 `listen-fire run announce_won`, where the file `announce_won.mvt` holds a manual listen for the function `Announce Won`, answered `no listen fires 'announce_won' on manual: add a listen`, though the file already had one. A run is named for the function a listen fires, not for the file. The message now says that `announce_won` is a file, which functions its manual listens fire, and what to type: `listen-fire run "Announce Won"`. A word that names no file with a manual listen keeps the old message.
- **A plugin called with one record where it takes its inputs by position is told so in one diagnostic that shows the call by position.** Before, `convert({ amount: 100, base: "PLN", target: "USD", date: d })` for a plugin that requires four inputs was told it was missing every input but the first, and that the record was the wrong type for `amount`, which read as a mistake of the checker. Now the one diagnostic reads `'convert' takes 4 arguments by position (amount, base, target, date), got 1, a record — write it by position: convert(100, "PLN", "USD", d)`. The call is shown by position where the record's keys are exactly the inputs (a key written as a string is the same key); where they are not, where the record holds a spread, or where the call would be longer than 200 characters or span lines, it ends `write it by position: convert(amount, base, target, date)`. A record handed through a name (`convert(r)`) is told the same way, with the inputs' names. The same call reads the same wherever it is written: a statement, a larger expression, a `through [ … ]` stage, a listen's filter, a wait's WHERE. Where the checker types the call without the text it was written in, or two calls in one wait's WHERE name the same members of their records, the diagnostic ends with the inputs' names (`convert(amount, base, target, date)`) in place of the values. A record is still the argument when the first input takes structured data or a record, or has no declared type.
  - Too many or too few arguments to a plugin are counted as a function's are, in one diagnostic: `'convert' takes 4 arguments by position (amount, base, target, date), got 2. It is missing 'target', 'date'`, and `…, then its settings as one record, got 6` for a plugin that has settings. Before, each argument past the inputs was reported once. A call in a listen's filter or a wait's WHERE takes no settings record, so its count says nothing of one.
  - The texts of `MOV_THROUGH_ARG_MISSING` and `MOV_THROUGH_BAD_ARG` for a wrong count changed. The codes did not.
  - The engine's refusal at run time of a plugin's call with a wrong count of arguments by position (`MOVENG_RUNTIME`) now reads the same text, followed by `— the checker should have caught this`. **A change:** the engine now also refuses a call with too few arguments, where before it called the plugin without them. A program the checker passed never reaches this refusal. Who can: a host that runs a program without checking it first.
- **A value that is a union of records is taken by a declared record when each member fits it.** `x = cond ? { a: 1 } : { a: 1, b: 2 }` then `f(x)`, for a function or a plugin that takes `<{ a?: number }>`, was refused (`… but this argument is { a: number } | { a: number, b: number }`), though each member fits, as TypeScript takes it. Now each member is judged by the rules one record gets: its required keys, the type of each key, and the rule that a record sharing no key with a record of only optional keys does not fit it. The value fits when every member does, at a function's argument, a plugin's, a typed variable and a return. A member that fails is named, `… but the member { b: number } of this argument has none of its keys: …`, under the same code. A union with a member that is no record (text) is refused as before. A key a declared record does not name is refused only on a record written in place, as for one record, so a union held in a name is not refused for it. A plugin's settings record names the union whole where it refuses.

## [0.18.0] - 2026-12-22

A new compatibility key. Most of its breaks are in the modules a program connects and in the parts listen-fire no longer builds in: the download carries no adapter module, so each is installed with `listen-fire add`; `@lf/email` is split into `@lf/resend` and `@lf/mailgun`, `@lf/google-sheets` is part of `@lf/google-drive`, `@lf/forms` is removed, the Telegram module has no linked identities, WhatsApp is reached through Meta only, the parts built into listen-fire are named for the role they fill, `@lf/system` is the unit `system`, the Slack module's environment variables are settings, and the Affinity module asks no model. listen-fire builds no model client in, and the Node judge, the Node Postgres limiter and four Node modules leave the release: a project adds the module that replaces each. Every Postgres address requires TLS unless it says `sslmode=disable`. A run's limit counts requests to outside systems, a module's answer has a size limit, and a walk a module cut short fails. It also keeps state for a module built as a WebAssembly component, lets a module fill the limiter, models and judge roles, moves files through a module's handle, warns on a walk that reads a large collection whole, and lets a module send the fields a program reads with each record. **Which pins it reads:** `0.18.x` only. A project pinned to `0.17.x` is refused by name (`lf.yaml pins engine 0.17.2, which this listen-fire (0.18.0) does not read; run `listen-fire upgrade``) and keeps running on a 0.17 engine. A run that is waiting under a 0.17 pin is refused by name when it resumes (`MOVENG_LANGUAGE_VERSION`). **To upgrade:** make the changes each section of the guide names, by hand, then run `listen-fire upgrade`, which moves the pin once every file checks clean. See [`docs/language/migrating-to-0.18.md`](docs/language/migrating-to-0.18.md), whose sections the breaks below name.

### Changed

- **Breaking, from 0.18.0: the download carries no adapter module, and no plugin but `web`** (guide, section 22). Install each module with `listen-fire add <name>` before `listen-fire connect <name>`. A project connected under 0.17 names its module in `externals/<name>/lf-external.yaml`, and `check` and `run` refuse it with the command to run: `external "airtable": @lf/airtable is not among this release's modules (<folder>). Run listen-fire add @lf/airtable, then run the command again.` A project that uses an adapter of 0.17 stays on 0.17.2 until that adapter is on the modules list. Why: each module is released and reviewed on its own, and the core presumes no vendor.
- **Breaking, from 0.18.0: the `@lf/forms` module is removed** (guide, section 4). A project that connects it stops at `listen-fire check`, which says the module is not installed. Why: it was an experiment that was never used. Embedders build their own page, and adapters to existing form products can come instead. Replace it with buttons on a message, or a module of your own that serves a page (`docs/writing-a-module.md`). The texts of `MOV_CALLBACK_RETIRED` and of `listen-fire call` now point at buttons on a message, or a module of your own, where they pointed at a form. The codes keep their names.
- **Breaking, from 0.18.0: the `@lf/email` module is split into `@lf/resend` and `@lf/mailgun`** (guide, section 2). A program connects the module of the provider its mail comes through: `` inbox = connect `@lf/resend` using mail `` for Resend, `` inbox = connect `@lf/mailgun` `` for Mailgun. The `Emails` edge, the `Email` record with its fields, and the `Attachments` edge keep their names, so the rest of the program does not change. A program that still names `@lf/email` fails `listen-fire check` with the ordinary error for a module that is not installed. A short name was never a way to connect an installed module, so `connect email`, `connect resend` and `connect mailgun` fail too: with `@lf/resend` installed, `connect resend` is refused with the package name as the fix, and with nothing installed the name is "no adapter here". Why: one module per provider can later be built as a WebAssembly module and listed on its own, and each provider's checks of who sent a message can be its own.
  - The connection is made again: `listen-fire add` and `listen-fire connect` the new module with the provider's webhook secret, then `listen-fire credential add`. The provider's webhook or route then points at the new connection's door.
  - The credential's fields are renamed, so a stored `email` credential is not read. `@lf/resend` asks for `apiKey` (it was `resendApiKey`) and `baseUrl` (it was `resendBaseUrl`); the key is needed, because Resend's webhook carries only the message's id. `@lf/mailgun` asks for `apiKey` (it was `mailgunApiKey`) and `sendingDomain` (it was `mailgunSendingDomain`), both for attachments only.
  - Each module's door checks only its own provider's signature. A project that received mail from both providers at one door now has two connections, two doors and two secrets.
  - Neither module reads the process environment. `INBOUND_EMAIL_ADDRESS`, `RESEND_API_KEY`, `MAILGUN_API_KEY`, `MAILGUN_SENDING_DOMAIN` and `OUTBOUND_EMAIL_FROM` are no longer read, and a module's description no longer shows a deployment's own address.
  - The code that sent mail is removed with `@lf/email`, with the credential fields only it read (`mailgunBaseUrl`, `from`, `fromName`). No program could call it.
  - Nothing kept under `email` is moved. A kept run or delivery still names `email`, so an attachment it holds is not fetched by the new module. Mail that arrives after the change is not affected. There is no migration of stored connections, runs or deliveries.
- **Breaking, from 0.18.0: the `@lf/google-sheets` module is removed, and Google Sheets is part of `@lf/google-drive`** (guide, section 3). A program connects `google_drive` where it connected `google_sheets`; the record types, edges, fields and the `spreadsheet:` argument keep their names. A program that still names `google_sheets` fails `listen-fire check` with the ordinary error for a module that is not installed. The sign in does not carry over: run `listen-fire connect @lf/google-drive`, then `listen-fire credential add --module @lf/google-drive <name>`, and grant the spreadsheets again. Retries follow the module kit's rules: Sheets tries a request 4 times where it tried 5, waits the `Retry-After` Google states, and no longer sends again a write answered with a server error. Why: one Google sign in reaches both Drive and Sheets, so one module holds both. The guide lists every retry difference.
- **Breaking, from 0.18.0: the Telegram module no longer has linked identities** (guide, section 5). The `Linked User` type, the `Linked Users` collection, a message's `Sender` edge and its `Sender Email` field are gone, and so is a direct message written to a Linked User. A program that names one fails `listen-fire check` with the ordinary error for a name the module does not have. A message keeps `Sender Id`, `Sender Username` and `Sender First Name`. A direct message is now written to the connection's `Messages` edge and names its chat: `` write tg-[:Messages]-> { `Chat Id`: "42", Text: "…" } ``, where a private chat's id is the person's Telegram user id; a reply still takes its chat from the message and refuses a `Chat Id`. A team check on `Sender Email` no longer works, and `sender_id` is what remains. Why: the feature needed a table that links a Telegram id to an email, and only the hosted platform runs the handshake that fills it; every host in this repository refused the door that reads it. A host that has such a table can offer it in a module of its own.
- **The Node judge (`@listen-fire/judge-llm`, `modules/judge-llm`) leaves the release; `judge=@lf/model` replaces it** (guide, section 10). A project that names no judge has `@builtin/none` before and after, so nothing changes for it. A project that ran it from the release's bundle, with `core: { judge: "@listen-fire/judge-llm" }` (or `@lf/judge-llm`), is refused by `check` and `run` with the two steps: run `listen-fire add judge=@lf/model` and write `core: { judge: "@lf/model" }` (`MODULE_NOT_INSTALLED`). Why: the release bundles no module, and the judge needs no Node.
- **Breaking, from 0.18.0: listen-fire builds no model client in, and the Anthropic client is the module `models=@lf/anthropic`** (guide, section 10; a new minor carries it). Nothing fills the models role unless `lf.yaml` names a module. A program that asks a model (`extract`, `extractOne`, or a judge module that declares `models`) is then refused by `check` and before any run, at the line that asks: `named.mvt:15:10: this program asks a model (extractOne), and nothing fills the models role: listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic, and write core: { models: "@lf/anthropic" } (MODELS_ROLE_EMPTY)`. A program that asks no model runs as before. No program changes. Why: the release bundles no module, and none of the models modules needs Node.
  - Run `listen-fire add models=@lf/anthropic` and `listen-fire connect models=@lf/anthropic`, and write `core: { models: "@lf/anthropic" }`. The key moves from the secrets entry `anthropic` to `models_anthropic`, and the setting `base_url` is now `base_url_override`. In the environment, `LF_SECRET__ANTHROPIC__API_KEY` is now `LF_SECRET__MODELS_ANTHROPIC__API_KEY`, with `LF_SECRET__MODELS_ANTHROPIC__MODULE=models=@lf/anthropic`.
  - The entry `anthropic` that names `@lf/anthropic` is refused by name, with the new entry's name and the commands, while `models_anthropic` is missing (`BUILTIN_NAME_RETIRED`). `core: { models: "@lf/anthropic" }` now names the installed module: until it is added, the refusal names `add`, then `connect`.
  - A judge module that asks a model is told of a failed call what the models module says, with nothing of the key or the base address; the host no longer rewrites the text.
  - A model call's cost line is labelled by the module, `model:claude-sonnet-5`, where the built in client wrote `anthropic/claude-sonnet-5`.
  - `listen-fire --contract-models` is removed: `--contract-models-slot` serves the installed module. The cargo feature `anthropic` is removed, and the image no longer copies the price table.
- **From 0.18.0, OpenAI and Gemini with an API key are the modules `models=@lf/openai` and `models=@lf/gemini`** (guide, section 10). Each takes `api_key`, `model` and `model_map`, so the `vendor` setting is not asked, and its secrets entry is `models_openai` or `models_gemini`. `@listen-fire/models` stays for Claude on Vertex and Gemini on Google Cloud, runs under Node, and a project that runs it from its own folder keeps running.
- **Breaking, from 0.18.0: the Cloud Tasks wake module, the models module, the Document AI OCR module and the S3 files module no longer come with listen-fire** (guide, section 16; a new minor carries it). Each is an npm package of its own (`@listen-fire/wake-cloud-tasks`, `@listen-fire/models`, `@listen-fire/document-ai`, `@listen-fire/s3-files`), published from a repository of its own, and each README says how to install it. They are not in the release archive, the Docker image or this repository, and the image's `externals/` folder no longer has the entries `s3_files`, `models`, `models_ocr`, `document_ai` and `wake_cloud_tasks`. A project that names one of the four in `lf.yaml` and builds on the image or the archive installs the package into `externals/<name>/` and copies its `lf-external.yaml` there; the name in `core:` stays. How listen-fire starts a module from `externals/<name>/lf-external.yaml` is unchanged. Why: the release bundles no module.
- **Breaking, from 0.18.0: the WhatsApp module reaches WhatsApp through Meta's Cloud API only; the way through Twilio is removed** (guide, section 17). A connection that went through Twilio stops working: connect `@lf/whatsapp` again with a Meta access token and the id of the phone number it sends from. A credential that still holds a Twilio account (`twilioAccountSid`, not empty) is refused when it is first used, naming the field and never its value. The module no longer reads a Twilio webhook or media address, has no `TWILIO` trigger kind, and its `lf.reaches` no longer names `api.twilio.com`. Why: through Twilio the credential held no auth token, so the module could never read media sent that way.
- **Breaking, from 0.18.0: a module that fills a role is written `role=@scope/name`, and the parts built into listen-fire have new names under `@builtin/`** (guide, section 6). A project pinned to 0.17 is not read by 0.18 (`listen-fire upgrade` moves the pin, once the names below are changed by hand). No program changes: the renamed names are in the project's settings file and in stored secrets. Why: a module that fills a role is now named for it, so an adapter can take a name such as `@lf/postgres` beside `limiter=@lf/postgres`, and a name under `@builtin/` cannot be installed.
  - The roles are `models`, `judge`, `store`, `files`, `limiter`, `browser`, `wake`, `ocr`, `secrets` and `movements`. Under `core:` in `lf.yaml` the key is the role, as before. Everywhere else the role leads the name and `=` joins them: `listen-fire connect store=@builtin/postgres`, a key in `lf.lock`, a folder under `lf-modules/`, a secrets entry's `module:`.
  - The built in parts are renamed as follows. Under `core:` write the second column. Elsewhere write the third.

    | before 0.18 | under `core:` | written form |
    |---|---|---|
    | `@lf/judge` | `judge: "@builtin/none"` | `judge=@builtin/none` |
    | `@lf/sqlite-store` | `store: "@builtin/sqlite"` | `store=@builtin/sqlite` |
    | `@lf/postgres-store` | `store: "@builtin/postgres"` | `store=@builtin/postgres` |
    | `@lf/local-files` | `files: "@builtin/local"` | `files=@builtin/local` |
    | `@lf/memory-limiter` | `limiter: "@builtin/memory"` | `limiter=@builtin/memory` |
    | `@lf/file-secrets` | `secrets: "@builtin/file"` | `secrets=@builtin/file` |
    | `@lf/folder-movements` | `movements: "@builtin/folder"` | `movements=@builtin/folder` |

  - An old name is refused with its new one, and nothing is read under it in silence. A project whose `lf.yaml` says `core: { store: "@lf/postgres-store" }` stops at load, and `check` and `run` print: `lf.yaml: core.store: "@lf/postgres-store" was the name of the built in store part before listen-fire 0.18. It is now store=@builtin/postgres: write core: { store: "@builtin/postgres" }. (BUILTIN_NAME_RETIRED)`. The fix is that line of `lf.yaml`. This refusal comes before the pin is read, so a project pinned to 0.17 meets it first.
  - A secrets entry that names an old name is refused when that part reads its settings (`BUILTIN_NAME_RETIRED`). A deployment that sets `LF_SECRET__POSTGRES_STORE__EXTERNAL=@lf/postgres-store` gets `the secrets entry "postgres_store" names @lf/postgres-store, the name of the built in store part before listen-fire 0.18. It is now store=@builtin/postgres: change the entry's external: to store=@builtin/postgres (in the environment, LF_SECRET__POSTGRES_STORE__EXTERNAL=store=@builtin/postgres).`
  - To fix it, change the value of the entry's `module:` or `external:` field to the written form. In the environment that is `LF_SECRET__<ENTRY>__MODULE` or `LF_SECRET__<ENTRY>__EXTERNAL`.
  - The entry keeps its own name, and its other fields stay.
  - `connect` now writes a built in part's entry under its role and name, `store_postgres`.
  - This repository's example deployment (`deploy/lf`) names its entry `STORE_POSTGRES` for that reason.
  - `listen-fire connect @lf/postgres-store` is refused with the new name (`BUILTIN_NAME_RETIRED`). `listen-fire connect @builtin/postgres` is refused with the written form (`BUILTIN_NEEDS_ROLE`). `credential add --module` and `modules show` give the same two refusals when no module of that name is installed. `modules show` and `modules test` refuse an old built in name with its new one before they look at the release's own folder, so the old name is never read as a module of that name. `modules test` takes no adapter installed in a project by its name: test an adapter by giving its folder. An adapter that really is named `@lf/postgres-store`, with credentials that say `module: "@lf/postgres-store"`, is untouched.
  - **`@builtin/` is kept for the parts built into listen-fire.** `add`, `install` and `modules publish` refuse a name under it (`MODULE_NAME_RESERVED`), and so does a registry entry whose manifest names one, when it is added. A lock key or a manifest under it is refused when the lock is read.
  - **What else a project can meet when it moves to 0.18:**
    - A value under `core:` in `lf.yaml` is the plain name, because the key gives the role. `core: { limiter: "limiter=@lf/postgres" }` is refused: `lf.yaml: core.limiter: write "@lf/postgres": the key gives the role. (MODULE_NAME_INVALID)`. Write `core: { limiter: "@lf/postgres" }`.
    - In a settings file under `externals/`, a `name:` that starts with `@` must be a module name, `@scope/name` (`MODULE_NAME_INVALID`). A `name:`, `module:` or `component:` under `@builtin/` is refused (`MODULE_NAME_RESERVED`). A `name:` or `module:` with white space at its start or end is refused.
    - Two modules that would read one secrets entry are refused when the project loads (`MODULE_NAME_TAKEN`). A project with its own module `externals/postgres` and the installed adapter `@lf/postgres` is one: both read the entry `postgres`. Rename the project's own module.
    - `listen-fire check` counts a secrets entry that records an old built in name as an error (`BUILTIN_NAME_RETIRED`). Before, only `run` refused it.
    - A modules list entry's `name` is the plain name, and `role` is its own field. An entry whose `name` is `limiter=@lf/postgres` is refused (`MODULES_LIST_ENTRY_INVALID`).
  - **`@lf/` grants nothing.** A name starting `@lf/` is an ordinary name. A module shares the one Node host because it comes from the release's own folder, or because its `lf-external.yaml` says `trusted: true`.
  - **`add` and `connect` are two commands.** `add` fetches a module. `connect` never does: for a module that is not installed it prints the `add` command.
  - **`lf.lock` is format 2.** Every command that writes the lock writes format 2. 0.18 still reads format 1, and a format 1 lock holds no role key. `@listen-fire/embed` reads formats 1 and 2. `listen-fire install --frozen` installs from a format 1 lock that differs from what would be written only in its format number, and leaves the file as it is. A 0.17 release refuses a format 2 lock by name (`LOCK_FORMAT_UNKNOWN`). Upgrade to 0.18 to read it. A module whose manifest says `role` has a folder `lf-modules/<role>=@<scope>/<name>/`, its entry is `list/<role>=@<scope>/<name>.json` in the modules list, and a package says it with `"lf": { "role": "limiter" }`.
  - **A module that fills a role can be added and stored. One that fills the limiter, models or judge role can also be run (see the entry under Added), and one that fills the limiter role can also be published.** `docs/contracts/module-lock.md` says which commands refuse the others and how. `docs/contracts/modules-list.md`, `docs/core-slots.md` and `docs/writing-a-module.md` have the rest.
- **Breaking, from 0.18.0: the Slack module's three environment settings are module settings, and it no longer exports its client** (guide, section 7). `SLACK_LOOKUP_TIMEOUT_MS`, `SLACK_LOOKUP_RETRIES` and `SLACK_LOOKUP_FAILURE_CACHE_MS` do nothing now. Set `lookup_timeout_ms` (default 2000), `lookup_retries` (default 0) and `lookup_failure_cache_ms` (default 5000) when connecting: `listen-fire connect @lf/slack --setting lookup_timeout_ms=3000`. A program that embeds listen-fire and imports `getSlackClient` or `slackLookupSettings` from `@listen-fire/slack` finds neither; it builds a client with `createSlackClient`, which takes the fetch to send through. No movement program changes. Why: a module built as a WebAssembly file reads no environment, and a client held for the whole process could not take the host's fetch. The package still exports `createSlackClient` and `lookupSettingsFrom`. The module also no longer uses `@slack/web-api`: every Slack call goes through the host's fetch, so a host that counts or limits requests sees them all. A read is now tried up to 4 times, waiting at most 20 seconds in all for a server error or a lost connection, where the library tried up to 10 times over about half an hour. A rate limit waits what `Retry-After` says when that is at most 120 seconds, up to 3 times in one call, and fails with the method and the wait named when it is longer or the 3 waits are spent. The library retried any status other than 200, a 403 included; a status other than 429 or a server error now fails at once, except for a lookup with `lookup_retries` above 0, which still asks again after any status other than 200.
- **Breaking, from 0.18.0: `system` is a run host unit, in every file's scope with no import, as `cron` and `manual` are** (a new minor carries it). `listen to system-[e:Events WHERE e.Kind == "Run Failed"]-> fire report` checks with no module installed: `listen-fire check` and `listen-fire catalog` describe its `Events` edge and the `Event` record from `crates/lf/data/system_unit.json`, the description `@lf/system` declares. listen-fire polls it in process, beside `cron`'s clock, from its own facts about runs and waits, with no module and no Node: a failure is reported once it is 10 seconds old, and each fact about a run is still kept in the loop breaker's ledger once. A file's own binding of the name `system` (an import alias, a variable, a parameter, a top-level connection) still replaces the unit in that file, as for `cron`. What breaks: `s = connect system` with no import names the package `@lf/system` and now fails `check` with `MODULE_RETIRED` (below); a project's own module named `system` is connected as `connect #system`, or listened to as `system` by name, which that module then describes. Why: the host's own events are the host's, not an installed module's.
- **Breaking, from 0.18.0: `@lf/system` is now the unit `system`, in scope with no import; `check` refuses the old name (`MODULE_RETIRED`)** (a new minor carries it). A file that imports or connects `@lf/system` fails `check`, `run`, `drain` and `serve` at its line: `@lf/system is no longer a module: the host's own events are the unit system, in every file's scope with no import or connect. Delete the import and the connect line, and write system-[e:Events WHERE …]-> where you wrote sys-[…]->.` `listen-fire connect @lf/system`, `add @lf/system` (before the modules list is read) and `modules publish` of a package named `@lf/system` refuse it with the same message, the bundled list no longer shows it, and a project's `externals/` folder that still runs it is refused when the project is read. `listen-fire upgrade` does not rewrite these lines ([Migrating to 0.18](docs/language/migrating-to-0.18.md#14-the-hosts-own-events-are-the-unit-system)). Why: the host's own events are built into each host, so no module is installed for them; refusing the name says what to write instead of failing as an unknown adapter. `modules/system` stays in the repository until it is deleted.
- **Breaking, from 0.18.0: the Postgres limiter is `limiter=@lf/postgres`, an installed WebAssembly module** (a new minor carries it). It counts the same token bucket as every limiter and keeps its counts in its own two tables, `limits` and `throttles`. It reaches the database over a connection listen-fire lends it, only to the host and port of its `url` setting, and checks the database's certificate in full. Why: a module that fills a role needs no Node, and listen-fire can keep it for the life of the process. A fleet that ran the Node limiter moves as the entry below says; the old tables are left for the operator to drop. See [a module that fills a role](docs/contracts/role-modules.md) and [the lent connection](docs/contracts/lent-connection.md).
  - A call is sent to a loaded module one at a time, so a slow statement holds up the other limiter calls of that process until it ends (10 seconds at most for a statement, 500 ms for a wait for a row, 30 seconds for any call). Other workers have their own connection and are not held up.
- **The Node process for the Postgres limiter (`@listen-fire/postgres-limiter`, `modules/postgres-limiter`) is gone** (a new minor carries it). A project that named `postgres_limiter` under `core: { limiter: }` (with its folder under `externals/`) is refused by name, by `check` and by `run`, with the commands to run (`LIMITER_NODE_RETIRED`). Why: the release bundles no module, and the limiter no longer needs Node. To move:
  1. `listen-fire add limiter=@lf/postgres`.
  2. `listen-fire connect limiter=@lf/postgres`: it asks for `url` (and `schema` if yours was not the default), writes the entry `limiter_postgres`, and creates the module's two tables.
  3. In `lf.yaml`, write `core: { limiter: "@lf/postgres" }` and delete the old `externals/postgres_limiter` folder.
  - **The counts do not carry over.** The module keeps a token bucket in a table named `limits`, where the Node limiter kept a rolling window in `calls` and its places in `permits`. The two share only the `throttles` table, which has the same shape, so a vendor's hold set by either is seen by both. While workers on both run, each kind stays within its own limit and together they can pass the sum: for "900 a minute", up to 900 a minute from the old workers and up to 854 from the new ones. A fleet that moves one worker at a time sees that for as long as it takes to move them.
  - **The old tables stay.** The module never reads, changes or drops `buckets`, `calls` or `permits` in its schema (`lf_postgres_limiter` unless `schema` says another). Once every worker runs the module, drop them: `drop table lf_postgres_limiter.buckets, lf_postgres_limiter.calls, lf_postgres_limiter.permits;`. Do not drop the schema: the module's own tables are in it. listen-fire never drops anything.
  - **The environment moves.** `LF_SECRET__POSTGRES_LIMITER__EXTERNAL=postgres_limiter` with `LF_SECRET__POSTGRES_LIMITER__URL` becomes `LF_SECRET__LIMITER_POSTGRES__MODULE=limiter=@lf/postgres` with `LF_SECRET__LIMITER_POSTGRES__URL` (and `__SCHEMA`). Run `listen-fire connect limiter=@lf/postgres` once with it set, as for the store.
  - **The connection string is read the module's way.** `ssl=true` is refused by name, and so is `sslrootcert`: give the install field `lf_tls_roots` a path to a PEM file of your own certificate authorities. Its `sslmode` is read by the rule stated once for both addresses in the entry about the store's address, which the Node limiter did not follow (it sent plain text when the URL named no mode). The module's README has the table.
- **Breaking, from 0.18.0: the Affinity module asks no model, so a write no longer adopts a record whose name only comes near** (guide, section 8). The module finds the record by its own rules: a company by its domain, then by its exact name in the workspace; a person by an email they hold, then by their exact first and last name unless the emails disagree. More than one record fitting a rule refuses the write. Anything else creates a new record. Say the workspace holds `Acme Limited`: a write of `{ Name: "Acme Ltd" }` now creates a second company, where a model used to pick `Acme Limited`. A company of the same name in Affinity's global data is not used either; the write creates the workspace's own. Why: a module that asks a model cannot be an installed WebAssembly module, and a guess inside the module hides a judgement from the program.
  - The rules, each with an example:
    - A domain finds the company that holds it, or the company that holds its parent domain, compared without scheme, `www.`, trailing slash or case: `https://www.acme.com/` and `app.acme.com` find the company holding `acme.com`.
    - A domain never finds a company through another site on the same host: `acme.substack.com` does not find the company holding `other.substack.com`, and `x.github.io` does not find the one holding `y.github.io`.
    - A name finds a company in the workspace whose name is exactly the written one, case ignored, spaces and punctuation counted: `acme` finds `Acme`, and `Acme Ltd` does not find `Acme Ltd.`.
    - An email finds the person who holds it, case ignored: `ADA@veltha.example` finds Ada when it is her second address.
    - A first and last name find the person of exactly that name, unless the write carries an email and that person holds only other emails: `Ada` `Veltha` with `ada@new.example` does not find an Ada Veltha who holds `ada@veltha.example`, and the write creates.
    - More than one record fitting the rule that decides refuses the write, saying how many records have that name and what to add: two companies named `Acme` refuse `{ Name: "Acme" }`, and `{ Name: "Acme", Domain: "acme.com" }` finds the one holding `acme.com`; for two people, write the email. A `match` by a name that more than one record has fails the run the same way: add the domain, or for a person the email, so one is found.
    - Anything else creates a new record. A Person or Organization valued field written by name follows the same rules.
  - A program that holds a messy name cleans it with extraction before the write: `name = extractOne([m.Body], PersonName)`, then `` write crm-[:Person]-> { `First name`: name?.first ?? "", `Last name`: name?.last ?? "" } ``. A program that must not create a record reads first, with `match crm-[:Organization]-> { Name: … }`, and decides.
  - A name is searched as written. The module no longer strips a title or letters after it, so `Dr Ada Veltha PhD` is a different name from `Ada Veltha`.
  - `Full name` is read only. A program reads it and filters by it, and a write names `First name` and `Last name`, in what it sets and in what it matches by. Before, `` write crm-[:Person]-> { `Full name`: "Jane Doe" } ``; now `` write crm-[:Person]-> { `First name`: "Jane", `Last name`: "Doe" } ``, and `` match crm-[:Person]-> { `First name`: "Jane", `Last name`: "Doe" } `` where it was a match by `Full name`. `listen-fire check` refuses the old forms with the ordinary error for a field the type does not have. A program that holds one text splits it with extraction first.
  - A location field takes a record of `street_address`, `city`, `state`, `country` and `continent`, each optional: `HQ: { city: "London", country: "United Kingdom" }`. Text is refused before that write changes anything, with a message that names the five keys; earlier writes of the run stand. The checker sees the field as `json`, so it does not refuse text itself.
  - A program that embeds the module no longer passes it `ctx.models`, and the package no longer depends on `@listen-fire/anthropic`.
- **Breaking, from 0.18.0: every Postgres address listen-fire reads treats `sslmode` by one rule** (the store's `url`, `store=@builtin/postgres`, `--store postgres://…`, `--contract-store`, the module state kept in Postgres, and the limiter's `url` of `limiter=@lf/postgres`; a new minor carries it). No `sslmode` reads as `verify-full`. `prefer`, `require`, `verify-ca` and `verify-full` all require TLS and check the certificate's chain and host name. Plain text is sent only when the address says `sslmode=disable`. Any other value (`allow`, an empty value, a wrong case) is refused by name. A server that offers no TLS is refused before the startup message, which holds the user name, is sent. Why: an address with no mode, or with `prefer`, fell back to plain text, so a password could be sent in it; `require` skipped every check and `verify-ca` the host name; and the store and the limiter read one word two ways. The store's code for "TLS if offered" and "TLS without checking" is deleted. `sslrootcert` stays on the store's address (it is how an operator with a private authority verifies); the limiter takes its roots from the install field `lf_tls_roots`. What to do, for each operator it touches:
  - **A database without TLS** (a container, a local database): end the address with `?sslmode=disable`, or turn TLS on at the database. The refusal says so: "From 0.18.0 an address without sslmode=disable requires TLS".
  - **`sslmode=require` with a certificate from a private authority** (it was accepted unchecked): name the authority's PEM file in the address, `sslrootcert=/path/to/ca.pem`.
  - **`sslmode=verify-ca` with a certificate whose name does not match the host in the address**: connect by a host name the certificate lists, or have the certificate list the name the address uses.
- **Breaking, from 0.18.0: the limiter slot's wire carries lengths of time, not instants** (a limiter module, `limiter=@lf/postgres` included; within adapter protocol 2, which does not move). A throttle says how long, `{ key, forMs }`, where it said until when, `{ key, until }`. A refusal says how long, `{ granted: false, retryAfterMs }`, where it said when, `{ granted: false, retryAt }`. Why: a limiter module may keep another clock than its host's, and `limiter=@lf/postgres` reads the database's. With a host an hour off the database, a vendor's 30 second hold was lost (221 of 300 calls granted right after it) or lasted an hour for the fleet, and a refused caller waited an hour or not at all. Now each side turns a length of time into an instant by its own clock, so both hold and wait as long as a host with a right clock. The author of a limiter module adds `forMs` to the limiter's own clock, answers how long until its refusal ends, and rebuilds (the Rust kit: `Grant::Refused { retry_after_ms }`, `LimiterThrottle { for_ms }`). A limiter of the earlier wire fails loudly, never quietly: listen-fire refuses a refusal with no `retryAfterMs`, naming the field and the wire of before 0.18.0, and a limiter of this release refuses a throttle with no `forMs` as `bad_request`. Nothing changes for a limiter in listen-fire's own process, nor for the limits door, which already took and answered `retryAfterMs`. See [the limiter slot](docs/contracts/limiter-slot.md).
- **Breaking, from 0.18.0: listen-fire's limiter reader refuses a `limiter.acquire` with no `holdMs`** (the limiter slot, within adapter protocol 2). It used to take an absent `holdMs` as 15 minutes; an absent or `null` one is now refused as `bad_request` (`holdMs: expected a whole number from 1 to 9007199254740991`), in the same text every limiter reader gives. Why: a host always sends one, and a reader that invented a time let a request out of its own limiter's rules. The remedy: a limiter client that left `holdMs` out sends it (the longest a permit may stay held, in milliseconds, for example `900000`).
- **A declared rate is now a token bucket in listen-fire's limiter and the engine's, not a rolling window** (the limiter slot, within adapter protocol 2). A module that declares `calls` per `per` sees its first calls go at once, up to a bucket of a quarter of 95% of `calls`, and then a steady rate of the rest: by default about 70% of the declared rate. No window ever passes more than the declared calls, and usually no more than 95% of them, less one: "900 a minute" sends 213 at once, then about 641 a minute, and never more than 854 in a minute, where before it sent 900 at once. A long loop is slower: 5,000 calls under "900 a minute" take about 7.5 minutes, where they took about 5. In this repository only `@lf/web`'s search declares a rate: its 14 a minute becomes 3 at once, then about 10 a minute. A module counted per provider request (`hostLimits`) slows the same way. Why: a vendor that counts its own window never sees the whole limit in one burst.
  - A module's author may set how many calls go at once with `burst`, beside `calls` and `per`: `{ "scope": "credential", "calls": 900, "per": "1m", "burst": 200 }` sends 200 at once, then 655 a minute. It is a whole number from 1 to 95% of `calls` less one; a limit of 1 or 2 calls takes none. A manifest with any other `burst` is refused when it is read, and a limiter refuses such a request as `bad_request`.
  - A refused call's `retryAt` comes up to a tenth of its wait later, at random, so calls refused together do not all ask again at once.
  - After a vendor's "slow down" (a 429's wait, or a budget spent) ends, calls resume at the steady rate: whenever the held caller asks, a bucket holds at most one token plus the refill since the hold's end, so "900 a minute" sends 11 in the first second after a hold, not 213, even on a bucket shared with other callers. The limiter contract has cases for it.
  - Listen-fire's limiter and the engine's refuse, as `bad_request`, a `cost`, `calls`, `perMs`, `concurrent` or `holdMs` that is not a whole number from 1 to 9007199254740991, a limit's `key` that is not a text, and `calls` without `perMs` or the reverse; a `null` there is read as absent. Before, the engine's limiter granted one call a window for a `calls` of 0 and every call for ever for a `perMs` of 0, and both built in limiters granted a `holdMs` of 0. A `burst` of 2^53 or of `"5"` gets the same text from every limiter. A limiter module's own `bad_request` reaches the caller as `bad_request`, where before it came as a `module_error` that may be tried again.
  - The limiter contract's cases (`limiterContractCases`) changed with it, so a limiter built outside this repository that passed the earlier cases fails these, and the hosted platform's limiter, which runs the same cases, changes when it adopts this release. An operator of the limiter built into listen-fire writes nothing: no setting changes. The Postgres limiter (`limiter=@lf/postgres`) is a token bucket in this release too, with the same rule after a hold, and an operator moves it as the entry for it below says. See [the limiter slot](docs/contracts/limiter-slot.md).
- **A sent `maxTokens` no longer means "do not continue" to a models module** (the models slot, within adapter protocol 2; a new minor carries it). listen-fire now always sends `maxTokens` (the ceiling for one request) and `maxContinuations` (how many times to continue a cut off reply), and a module still cut off after that must answer `truncated: true`, for which listen-fire fails the call; a module written by others that ignores both returns a cut off reply that nothing flags. See [the models slot](docs/contracts/models-slot.md).
- **Breaking, from 0.18.0: a run's limit counts requests to outside systems, not calls to modules** (a new minor carries it). The limit of 2,000 calls to modules stood in for three costs and stopped ordinary programs: one that read three fields of each deal failed at 334 deals. The limit is now `maxRunRequests` in `lf.yaml` (10,000 by default, kept across the run's waits), and the failure is `RunRequestLimitExceeded`, not `AdapterCallCeilingExceeded`. A Node served module's call counts what the module states (`requests` on its answer, or 1); a WebAssembly module's web requests count one by one whether or not it declares `hostLimits`; the host's read of a file link, a token refresh and a `fire`'s file fetches count 1 each. Calls to a model, the judge and text from scans are not counted: the cost limit prices them. The embed host and the fragment API have no request limit. Adapter protocol 2.12 carries it.
  - Unset `REMOTE_ADAPTER_MAX_CALLS_PER_RUN`: it is retired, and a host that sets it refuses every run, naming it.
  - A value in `lf.yaml` that cannot be read stops `listen-fire` when it starts, naming the setting.
  - A store module must answer `runs.requests` and `runs.addRequests`; a run fails by name when it does not. The Postgres store's migration 23 adds the column.
- **Breaking, from 0.18.0: one answer from a module is refused above `maxAnswerBytes`** (`lf.yaml`, 16 MiB by default; `ModuleAnswerTooLarge`). Before, it was read whole with no bound. A write whose answer is refused after the request was sent reads as one that may have been applied.
- **Breaking, from 0.18.0: a walk a module cut at its own ceiling fails** (`MOVENG_WALK_CUT`) unless the program's `LIMIT` was reached and the module sorts in the walk's order; before, the walk ended short without a word. A module says it cut with `more: true` on the last page of `iterateRelatedPage`, and declares the edge's `ceiling`. `listen-fire check` warns of a hop over such an edge with no `LIMIT` within the ceiling, or with an `ORDER BY` the module does not apply (`MOV_WALK_CEILING`). A walk inside an expression over a module that streams reads through the paged call and fails the same way; an `EXISTS` stops at the first record that holds, and over a cut list fails only when none it read holds. Gmail is the first module to say it: a walk of `Messages` stops at 100 messages, and the settings `search_ceiling` and `search_pages` raise it.
  - A walk's kept records are one count for the walk, across its start records and hops, against `MOVEMENT_MAX_COLLECTION_ITEMS`: it fails while it fetches, not after every record is held.
  - The engine's own limit of 10,000 pages for one walk has no override yet.
- **Breaking, from 0.18.0: a private key in any other field of a credential is refused by every host that runs adapters** (a new minor carries it). A value shaped like a private key (a PEM block, or Google's key file) in any field of a credential other than the key field of a `jwtBearer` one, or in a setting of an adapter, fails the call before it is sent, as `PRIVATE_KEY_IN_FIELD: the field {field} holds a private key; {module} is sent every field but {key}`, in listen-fire, `@listen-fire/embed`, `@listen-fire/module-kit`'s component host and `@listen-fire/engine`'s client of a module at a URL. `credential add`, `credential update` and `connect` refuse one typed into another field at once. Why: a key in an ordinary field was sent to the module whole. An embedder or an operator who keeps a PEM in an ordinary credential field (a `static` credential's `service_account_json`, say) now gets this refusal by name on the next call. What to do: put the key in the key field of a `jwtBearer` credential, with a module that declares one ([signing in with a key](docs/contracts/signing-in-with-a-key.md#a-private-key-in-any-other-field-is-refused)), or keep it where the module reads it without a credential field or setting. A role module that declares no credential is not held to this (the three older Google role modules still read a Google key as a setting).
- **Breaking, from 0.18.0: a `fire` that passes a file stores it when it runs** (a program that fires with a file argument). Before, the later run asked the file's module on its first read. Now a `fire` fails, and starts no run, when the module that owns the file is not connected there, when more than one connection of it is, or when the vendor refuses the file. A program that fired a file of a module it does not connect, or a file the vendor served late, stops at the `fire`. Connect the module in the project that fires, or fire with a file the project holds.
- **Breaking, from 0.18.0: a read of a file whose bytes cannot be had fails the step** (a program that reads the text or bytes of a file that a module owns). Before, the program was given null and the run's trace held a warning, so a broken file looked the same as a file with nothing in it. Now the step fails and names the file, whether the module's `resolveFileRef` failed, the module's body ended before its stated size, the store refused the copy, the module is not connected or is connected more than once, or the vendor's link failed: the vendor answered 404, the vendor closed the connection before the whole file arrived, the vendor could not be reached, the vendor's answer was not HTTP. The failure never holds the link, because a link can carry the vendor's signed token. Before a link fails, the host fetches it again after a 429, a 5xx or a dropped connection (up to four tries, inside the call time limit). A program that read such a file and went on with null now stops there. To go on past a file it cannot read, read it inside `map`, `filter` or `all` with `onError: "warn"` (or `"ignore"`): the member whose read fails is left out, and `"warn"` puts the failure, naming the file, on the run's trace. The run's own limits are never forgiven, a module call ceiling among them. A file with no owner, and a stored file the project's own store no longer holds, still read as unreadable with a warning.

  ```
  texts = map(files, (f) => {
    return File.read(f)
  }, { onError: "warn" })
  ```
- **Breaking, from 0.18.0: a stored file that nothing mentions is deleted** (a project that keeps a file's handle outside its database). Before, nothing deleted a stored file. Now a file older than 24 hours is deleted when the run that stored it is over and nothing in the project's database mentions its id: a handle copied into another system as text is not a mention. A copy made for a vendor to fetch by URL is deleted 24 hours after it was made, where it lasted for ever. A program that sends a vendor a URL it fetches later than a day, or reads a file by a handle it kept elsewhere, fails to read it. Keep the file value in a record, or store the file again when it is needed.
- **Breaking, from 0.18.0: a credential field named `baseUrl` no longer lets a WebAssembly module reach its address by that name** (a new minor carries it). A module names the credential field that holds its address in its package: `"lf": { "addressField": "baseUrl" }`. listen-fire then lends that address's scheme, host and port per call: a call made with a credential may reach the address in that credential's field, and no other credential's, and no other port or scheme of its host. A module's update to that field is refused in any letter case, whether it runs as a component or is served by Node. A request that names no call (one not sent through the call's `ctx.fetch`) reaches the package's own hosts and `--base-url` only. An address changed by `credential update` is lent at the next call of a command run after it; a running `listen-fire serve` keeps the old value until it is restarted. `--base-url` lends its own scheme, host and port to every call of the install, not every port of its host. Why: the module says which field is its address, and the person who types it sees what it lends. A module that read its address from `baseUrl` adds that one line to its `package.json`; every WebAssembly module in this release that reads `baseUrl` has it (affinity, resend and mcp, which Node serves, do not yet). A module pinned in `lf.lock` before this release lends nothing from `baseUrl` until it is added again.
- A WebAssembly component that declares `hostLimits` has each of its web requests counted by `listen-fire` against the limits it declares, not each call, and is no longer refused by name. A request waits at most 120 s for a place (`LF_MODULE_REQUEST_WAIT_MS`); past that, or when the limiter fails, it is not sent and the component's fetch fails with `connection-limit-reached` (the module kit's `LF_LIMIT_REACHED`). A 429, or a 503 with a `Retry-After`, holds the credential's next requests. `LF_MODULE_REQUESTS_ASKING` (8) and `LF_MODULE_DECLARED_LIMITS` (16) are the other two numbers. Breaking for a saved project: a component may make no web request while it answers its `manifest` call, a module may declare at most 16 limits, and an external's name may not contain `|`.
- **Breaking, from 0.18.0: every WebAssembly module a Node host runs has a time limit of 300 seconds on each call** (`@listen-fire/module-kit`). Before, a call to such a module had no limit, and a call that never answered held the program that runs listen-fire in its own process for ever. Now a call that runs past the limit fails with `module "{name}" did not answer "{method}" within {seconds}s`. `listen-fire` has had a limit all along (`callTimeout`). A program that loads components and needs longer sets `callDeadlineMs` when it loads them.
- **Breaking, from 0.18.0: the lock reader in `@listen-fire/embed` refuses a component whose `capabilities` is not a list of known names** (`state` or `connect`). Before, it did not read the field. `listen-fire` has always refused such a lock, and now both read one `lf.lock` the same way. The fix is to correct `capabilities` in the lock's manifest for that module, or rebuild and install the module again.
- **Breaking, from 0.18.0: the modules shipped from this repository read a list to its end or fail, and a write that may have been made is not sent again** (guide, section 21; each module's own minor carries its breaks, listed in its `CHANGELOG.md`). A read that a module used to cut short (Slack's history, members and users, Gmail's search and resync, Dropbox's folders, Affinity's interactions, Attio's attributes) now reads every page up to a setting or fails by name. A write answered with a server error, or whose answer was lost, is sent once and fails as one that may have been applied. A value a vendor cannot take fails the write by name, where it was dropped. A module built as a WebAssembly component reads a file's bytes through its handle, so under Node a file argument fails on first use. Why: a program that read part of a list as the whole list, or made a write twice, gave a wrong answer and no sign of it.
- **A module that runs as a Node process installs from the modules list, behind a warning** (0.18.0). The list's entry for a module holds a `node` block; `listen-fire add ocr=@acme/doc` installs the npm package with your own npm into `lf-modules/`, and `lf.lock` pins its checksum (a `node` entry in place of `source`, `digest`, `checksum` and `manifest`; a listen-fire before 0.18 refuses such a lock by name, `LOCK_FIELD_UNKNOWN`). Before npm runs, `add`, `install` and `update` print a warning to the error stream: the packages and size on disk, the node it needs, the hosts its author says it reaches, where it was built, and that listen-fire does not limit what it does (it can reach any address, read and write any file your user can, and start other programs). You answer `y` at a terminal, or pass `--yes`, which still prints the warning; with no terminal and no `--yes` the command is refused (`NODE_MODULE_NOT_CONSENTED`). `install` and `update` gained `--yes`: a build runs `listen-fire install --frozen --yes`. A start of the module refuses a project folder this machine did not install it in (`NODE_MODULE_NOT_INSTALLED_HERE`; `listen-fire install` is the remedy). `update` refuses a newer version of the other kind (`UPDATE_KIND_CHANGES`; `add <name>@<version>` takes it). The three Google modules take a service account's private key as a setting and sign with it themselves, and their entries say so. [A Node module](docs/contracts/module-lock.md#a-node-module), [writing one](docs/writing-a-module.md#a-module-that-runs-on-node).
- **`listen-fire modules show` says what a module is and what it limits** (0.18.0). A WebAssembly component: it runs inside listen-fire and sends its web requests only to the hosts it declares, or, when its author says it may reach any host, says so and quotes the author's reason. A Node module: the warning's lines without the question, and its package, checksum, size, install scripts and, before install, its source and commit. Before install it reads the list's entry; after, `lf.lock` and the installed folder, with no network, and only when a start would take the folder as this machine's own install (otherwise it says `Not installed on this machine` and the refusal a start would give). The package count is the packages npm placed. `--packages` lists every package, and `--json` carries the same facts ([lf-json](docs/lf-json.md)).
- **A role module that runs as a Node process is held to the same answer size as a WebAssembly one, in every role except store and movements** (0.18.0). A longer answer fails the call as `ROLE_ANSWER_TOO_LARGE`, and the answer is read only up to the limit ([run limits](docs/contracts/run-limits.md)).
- **A request whose address holds a user name or password is refused before it is sent, and an IPv6 address is compared in one form** (0.18.0). A module's request, and a file the module hands the host to fetch, to an origin the module may reach but with a user name or password in the address, is refused; the log and the error name the origin only (`a URL with a user name or password is not sent`). `[0:0:0:0:0:0:0:1]` and `[::1]` are one host wherever the host compares addresses; a literal that does not parse, a zone id included, lends and reaches nothing, and `[::ffff:127.0.0.1]` stays an IPv6 host.
- **`listen-fire connect` no longer asks about a setting that has a default** (0.18.0). A setting a module declares optional is left at its default and not stored; `--setting <name>=<value>` gives one at connect or later (`connect <module> --yes --setting …` keeps every key and secret already stored, and `--setting <name>=` removes the value, which is the default again). `connect` ends with one line saying how many settings it left and the command that changes one. A script that piped a blank line for each optional setting pipes fewer lines now. An optional setting that is a secret is the exception: it has no default, so at a terminal `connect` asks for it with hidden input (return skips it); under `--yes` or with no terminal it is not asked and not required, and the line after the connect says how many were not asked. A setting without a default is asked as before, and `--yes` names the flag it lacks. Connecting again with `--setting <name>=` for an adapter's setting now removes the stored value; before, the old value stayed.
- `listen-fire connect` asks a module's credential questions (its webhook secret, its OAuth app's client id, client secret and redirect port) before the module's own settings: what is required comes before what is optional. Before, a module with settings asked them first, so `connect @lf/gmail` asked its optional search limit before the client id. A script that pipes answers to `connect` in the old order, for a module with both settings and an OAuth app, must put the settings' answers after the OAuth app's.
- **The embedded host has the unit `system`, and the release no longer ships a `system` module** (0.18.0). `createEmbeddedHost` puts `system` in every tenant's scope with no connection, as it does `manual`; nothing arrives until the embedder calls `systemEvents` over its own facts and `dispatch`es the arrivals under the adapter type `system` ([Embedding](docs/embedding.md#telling-programs-what-happened-to-the-host)). A module registered under that adapter type replaces the unit. The folder `modules/system` is marked private, so the bundle and npm no longer carry it, and the handbook's chapter on it is `system:system`.
- A module may declare a `jwtBearer` credential: listen-fire signs a short statement with the credential's private key and exchanges it for a token at the address the manifest declares as data. listen-fire leaves the key field out of every credential and setting it sends an adapter module. Once it has read the declaration it refuses a served module whose bearer field is the key; on the first manifest call, before any declaration is read, it relies on a test of the value's shape and does not send a value that holds a private key as the bearer; a module served as its own process on the same machine can still read the secrets file, and the secrets role module stores and answers every field, the key included. The host refuses a declaration it cannot hold to its rules as `CREDENTIAL_DECLARATION_REFUSED` (an `aud`, `iat`, `exp` or `nbf` claim; a claim or address naming a secret field, the key or a field listen-fire keeps; a token host the package does not list, a package that may reach any host, or a module reached at a URL that is not this machine; a module answering `refreshCredential`; a reserved exchange header; a kept field that is not a new name, or more than `LF_TOKEN_MOST_KEPT_FIELDS`, default 4; a field listen-fire reads as configuration other than `baseUrl`; two fields, or two credentials, whose names differ only in case; a setting, position arg, other credential's field or `auth.field` named as the key), and a module's update to a field the signing reads as `CREDENTIAL_UPDATE_REFUSED`, however the module is reached. The Node hosts (`@listen-fire/engine`'s remote host, `@listen-fire/module-kit`'s component host, and `@listen-fire/embed`) read the declaration under the same rules and make the token too, handing the module the token and never the key; there is no `connect` there, so the embedding program approves the declaration with `tokenDeclarationOf` (see [signing in with a key](docs/contracts/signing-in-with-a-key.md)). listen-fire makes the token itself: it reads the key (PKCS #8 or PKCS #1 RSA, 2048 to 4096 bits, else `SIGNING_KEY_INVALID`), builds and parses the token address once (a field's value there holds only letters, digits, `-`, `_` and `.`, else `TOKEN_ADDRESS_REFUSED`), signs the statement (RS256), posts it once, and keeps the token on the credential's entry with its end and the kept answer fields. The statement's `exp - iat` as sent is its declared `statementSeconds`. Each attempt and its failure are written on the entry and kept in the process's memory, and no other is made within `LF_TOKEN_ATTEMPT_GAP_MS` of the later of the two; another process sees an attempt only once it is written, so an entry from the environment holds the gap in one thread of one process only. A lifetime under `LF_TOKEN_SHORTEST_SECONDS` is a failed refresh. The declaration a person read is pinned: `listen-fire credential add` and `update` print how the token is made (the token address with its host, each claim, the audience, the headers, what is kept) before the key is asked, read Google's key file typed into the key field, and store the declaration's digest, the key field's name and the kept fields' names on the entry; `listen-fire connect` pins it for the credentials made as it without asking for the key, and `connect <module> --print-pin` prints the values to set for an entry from the environment. listen-fire makes no token from a declaration that differs from the pinned one, or with no pin: `TOKEN_DECLARATION_CHANGED`; a token already held is used until it ends. The stored key field's name withholds that field from every call to an adapter module and to a WebAssembly role module, the first manifest call included. A call to an adapter that would carry a value shaped like a private key in any of its settings or credential fields, for every kind of credential, fails as `PRIVATE_KEY_IN_FIELD` before it is sent, and `credential add`, `update` and `connect` refuse one typed into a field other than the key; a WebAssembly role module that declares a `jwtBearer` credential, or whose install is pinned, fails such a call the same way; a `jwtBearer` credential's token fields set in the environment are refused. Every token call, the OAuth refresh and code exchange included, now ends within `LF_TOKEN_CALL_TIMEOUT_MS` (default 10000; the credential lock's wait and a module's lease follow it) and says `user-agent: listen-fire/<release>`. The numbers, each with a default and an `LF_` override read at start: `LF_TOKEN_CALL_TIMEOUT_MS` 10000, `LF_TOKEN_MOST_SECONDS` 3600, `LF_TOKEN_SHORTEST_SECONDS` 120, `LF_TOKEN_ATTEMPT_GAP_MS` 10000 (under the shortest lifetime less 30 seconds), `LF_TOKEN_BACKDATE_SECONDS` 60 (under every declared `statementSeconds`), `LF_TOKEN_MOST_BYTES` 16384, `LF_TOKEN_KEPT_FIELD_BYTES` 2048 (`docs/contracts/adapter-protocol.md`). Adapter protocol 2.14, listen-fire 0.18.0: additive for a module, with narrow breaks: no module may declare a credential field whose name starts with `lf_` (before, only `lf_state_id` was refused), no module may update a field listen-fire reads as configuration however it is reached (before, only a WebAssembly module was refused), and a manifest that declares one credential name twice is refused, as the TypeScript schema already refused it; listen-fire also takes two names that differ only in case as the same name, so it refuses those too; a call that would carry a value shaped like a private key in a setting or a credential field now fails before it is sent, whatever kind of credential it is; a module's update to a configuration field is refused whatever the case of its name, the `outgoing_` fields included; and every OAuth refresh and code exchange now ends within `LF_TOKEN_CALL_TIMEOUT_MS` (10 seconds by default; before, it had no time limit) and says `user-agent: listen-fire/<release>`.
- A `jwtBearer` declaration is printed before its key is asked for, and a changed one is approved only by an answer at a terminal or by its digest. `--yes`, or input that is not a terminal, approves only a credential that holds no pin yet; a credential pinned to another declaration is changed only at a terminal, whose question says it is a change and whose default is no, or with `--approve-declaration <digest>` (the digest `connect --print-pin` prints), which `connect`, `credential add` and `credential update` take. Otherwise the command writes nothing and fails as `TOKEN_DECLARATION_NOT_APPROVED` with the new declaration's printout; a digest that is no declaration's fails as `DECLARATION_DIGEST_DIFFERS`. For an entry that lives in the environment, whoever sets the environment approves by setting the digest. The digest now also names the module the declaration was approved for. Every string of a `jwtBearer` declaration is refused when it is read if it holds a control, invisible or direction changing character, or is longer than 128 characters for a name and 2048 for a text, and the printout writes each text from the module quoted and escaped. The key question takes a PEM or a Google service account's whole JSON key file pasted over many lines as one answer, says only how many lines it read, and refuses one left incomplete as `PASTED_VALUE_INCOMPLETE`; a private key typed at another question is refused at once, before anything typed is printed. A call whose settings or fields hold a private key now fails before any token is made for it.
- A WebAssembly module that fills a role may declare one credential in its manifest answer, which its install entry fills. Its settings carry no `lf_token_` field, not `access_token` or `expires_at`, and not the field the declaration or the install's stored key field name gives as the key, on any call; they carry no kept answer field from the second call on (from the first when the install is pinned, since the pin stores their names); its first call, which asks what it declares, leaves out every setting whose value is shaped like a private key, whatever it declares, and `listen-fire connect` prints a line naming each one. Every later call to one that declares a `jwtBearer` credential carries `credential` beside `settings`, with the token listen-fire makes from the install entry as it makes an adapter's (the install's `oauth_token_url` replaces the token address); a role with no install entry fails such a call by name, and `connect` makes no token while it sets the module up, before it writes the entry. `listen-fire connect role=@publisher/name` prints the declaration, with a line saying one copy of the module serves every tenant, and pins the install; under `--yes` or input that is not a terminal it refuses, by name and writing nothing, an install that holds no value for a credential field the declaration does not mark optional (the key above all), saying to put it in the install's entry of the secrets file or in `LF_SECRET__<ENTRY>__<FIELD>`. A role module that declares a credential of another kind (`static`, `oauth2`) is refused by name, since only `jwtBearer` is offered to a role module in this release. A role module served as its own process that declares a `jwtBearer` credential is refused as `CREDENTIAL_DECLARATION_REFUSED`; the role modules served as processes that declare none (`document-ai`, `models`, `wake-cloud-tasks`) are sent their settings as before from their second call on, a Google key included; their first call, which asks what they declare, carries no setting when the install holds a stored key field name or a value shaped like a private key.
- A `jwtBearer` declaration holds at most 32 claims and at most 16 of each other list or map (its fields, token address parts and exchange headers), and each name at most 128 characters and each text 2048; a declaration past one is refused as `CREDENTIAL_DECLARATION_REFUSED`, naming the member.
- On a Node host a `jwtBearer` credential's `oauth_token_url` is honoured only when the embedding program sets `allowTokenAddressOverride` (`createEmbeddedHost({ allowTokenAddressOverride: true })`), because on a host that serves many tenants the field is the tenant's; with the option off a credential whose field differs from the declared token address is refused by name. The Node token call also reads at most 1 MiB of the answer, as listen-fire's own host does.
- A `jwtBearer` declaration's token address may not name this machine (`localhost`, a name ending in `.localhost`, a loopback or unspecified address); only an operator's `oauth_token_url` may, where the host accepts one (listen-fire's tool does, as before; a Node host does when its embedding program sets `allowTokenAddressOverride`).
- A `jwtBearer` declaration may not name a claim `__proto__`, `constructor` or `prototype`, and a text in it may not hold a lone surrogate; `statementSeconds` written `300.0` reads as 300 on both hosts. The Rust host and the Node hosts now agree on all three.
- **The secrets file's locks are the operating system's locks on the lock files beside it** (listen-fire 0.18). A lock ends when its holder lets go or its process ends; it is never taken over for its age, and its file stays in place. A folder whose file system has no file locks, such as some network shares, refuses a refresh or a change by name rather than run it unlocked. A listen-fire 0.17 and a 0.18 on one secrets file do not lock each other out: 0.17 takes a lock file over by its age and deletes it, while 0.18 keeps it open. If both run at once, one credential may be exchanged for a token twice, and a write to another entry of the file may be lost. Do not run 0.17 and 0.18 against one secrets file at the same time.
- A module's `resolveEntity` candidate may carry `exact`. `true` says the module's own rule found this record, and `unique by (FUZZY …)` takes it without asking the judge when it is the only exact candidate; `false` says it is never taken without the judge; none compares the written fields as before. Two exact candidates go to the judge. A value that is not a boolean fails the write by name. Adapter protocol 2.13, additive (an older host ignores it), listen-fire 0.18.0.
- A module may declare `lf.reachesAnyHost`, one sentence of 1 to 300 characters saying why it cannot name the hosts it reaches. `listen-fire` then lets its requests, and the URLs it hands its host to fetch, go to any host over https on port 443, prints the sentence before `add` asks, shows it in `update`, `lf.lock` and `listen-fire modules`, refuses a listed module whose entry in the modules list does not hold the same sentence, and refuses an `update` to a version that newly declares it. Plain http, other ports and redirects stay refused for a host the module does not name. `@lf/attio` and `@lf/whatsapp` declare it, and WhatsApp sends its access token to the link Meta's answer names over https with no user info. Nothing changes for a module that does not declare it.
- A write to a component that declares `files` gets each file that lives at a vendor stored by the host first, as a `fire` stores its files, and the component reads it with `ctx.files.read`. Before, the component was sent a link on the host's own address, which a component may not reach, so the write failed with a vendor that is not on the host's machine. A module served by Node still receives the link ([module files](docs/contracts/module-files.md#a-write-and-files)).
- **A module loaded as a WebAssembly component has at most 1 GiB of memory for each copy** (an adapter, and a module that fills a role). A call whose copy asks for more fails, naming the module and the limit: `module "airtable" asked for more memory during "describe" than the 1073741824 bytes one copy of it may have; it starts afresh on the next call`. A module that fills a role is told `the module asked for more memory than the 1073741824 bytes one copy of it may have; the copy was dropped`, after its role, its name and the method. The copy is dropped, and the next call starts a fresh one. Each loaded module has one current copy of 1 GiB at most; the old copies below stay beside it until their last call ends, and an answer copied out to listen-fire is not counted in a copy's 1 GiB. Why: a module could grow to the 4 GiB WebAssembly holds, and a kept copy stayed that large for the life of the process. The limit is not a setting.
- **A web request a component module starts ends with its call, and one made before any call is refused** (an adapter, and a module that fills a role, loaded as a WebAssembly component). A component that starts a request and returns without waiting for it has that request ended: the body stops and the connection is dropped, where before the request went on after the call. A request made by several calls at once ends when the last of them ends. A component that sends a request while it is being loaded, before any call, is refused: `a request to <host> was made by work that belongs to no call of "<module>"`. A request counts its body against the call named in its `lf-call` header when that call is running on the copy, and against every call running there when it names none; every body is counted, whatever length it declares, and a body is refused when two `Content-Length` headers disagree.
- **A module's log lines no longer hold up or fail its calls** (an adapter, and a module that fills a role, loaded as a WebAssembly component). One writer, on a thread of its own, writes every module's lines to the error output: a full pipe makes it wait, and never fails a call or holds a module's thread. listen-fire keeps at most 1,000 lines of a module's for each call and says how many more it dropped (`5 more lines were dropped: listen-fire keeps at most 1000 lines of a module's for each call`); a line over 16 KiB is cut, and says how long it was. When the writer falls 4,096 lines behind, later lines are dropped and one line counts them. Why: a module that logged a million lines held up the other calls of its copy for seconds, and a full error output could fail a call.
- **A models, OCR or judge module's cost line that no run's spend can hold is refused as malformed** (a module that fills the models, OCR or judge role). A line whose microdollars are negative, not a number, or at or past the largest whole number a spend holds fails the call (`… models.call answered a malformed cost: a line of more microdollars than a cost holds`), where `1e30` was stored as the largest spend there is. A call whose honest cost takes a run past its cap is counted as an ordinary model call's is: the run is stopped before its next priced call.
- **`check` refuses what a run refuses of an installed module, and reads a setting as a run does** (listen-fire 0.18). A lock whose models module declares `capabilities: ["models"]` is refused by `check` (`MODULE_CAPABILITY_NOT_LENT`), where only a run refused it. A setting of spaces alone is no value, so the module that needs it is not ready, in `check` and in a run. Several secrets entries that name one installed role module draw a `check` warning that names the entry a run reads and each one it does not (`SECRETS_ENTRY_UNREAD`). An adapter whose lock declares `models` is refused when it is loaded, as `check` refuses it.
- **On a Postgres store a module is told the team's id as the tenant, in every command and run** (listen-fire 0.18). Commands outside a run used to tell it `local`. A module that keeps anything by the tenant it is told sees the team's id now, so what it kept under `local` is not found by those commands. No module that ships with listen-fire keeps anything by the tenant. `connect`, `credential` and `modules show <name>` take no team and act as the default team.
- **A write that ended without its module's answer is marked as one that may have been applied** (a module built as a WebAssembly component, and one served as its own process). A write whose call ran past `callTimeout`, whose copy was stopped, or whose module trapped may have been made all the same. Before, its run was stored failed with no mark, and `listen-fire runs rerun` ran it again without a word, so the write was made twice. Now the run is marked `writeFailed: mayHaveApplied`, `runs rerun` refuses it with the existing text, and `--force` runs it again. A read that times out is not marked. The same holds for a module served as its own process: a write whose request was sent and not answered within `callTimeout` is marked. A write that never reached the module (connection refused, the process not there) is not marked, as before. See [the upgrade guide](docs/language/migrating-to-0.18.md#11-a-write-that-timed-out-needs---force-to-run-again), section 11.
- **A file over 100 MB stored before this release is refused when a module is handed it** (the files slot, within adapter protocol 2). A file is now read in pieces and counted, where before it was read whole, so a file already in the store that is larger than the 100 MB (104857600 bytes) limit is refused with "the file \"name\" is over the limit of 104857600 bytes" at the moment a module, a read of its text or a copy for a vendor asks for it. Nothing is deleted, and the file stays in the store. A file through a files module is also refused past 16 MiB, by the module's name, where the local files module answered "not found".
- **A missing local file's error text changed.** A handle that is not the asking tenant's, or names a way out of the folder, was "no stored document lf-files:movement-files/other/ab/x.pdf in /project/.lf/files"; it is now "the file lf-files:movement-files/other/ab/x.pdf is not a stored document of this project". A file of the tenant's own that is gone still says "no stored document <handle> in <folder>".
- **A copy made for a vendor that fetches by URL is served with the type it was stored under**, where it was served with no type; a stored type that is no header value is still served as `application/octet-stream`. The copy is also served with `X-Content-Type-Options: nosniff` and `Content-Security-Policy: sandbox; default-src 'none'`, so a browser that opens the address does not run it as a page of the listener. The bytes are unchanged.
- **A stored file whose place is a link, a folder or a pipe is refused when it is read**, with `{path} is not a file`, where the read followed it or waited on it. Nothing changes for a file listen-fire stored.
- `listen-fire add` says which credential field's address a module may reach. `listen-fire credential add` and `credential update` say it again before that question, and after it print what was lent, for example `airtable may reach http://127.0.0.1:9001 in the calls made with work.`: the scheme, host and port only. An address that is not an http or https URL with a host is refused as it is typed. An update to a module that names the field, or names another, is not taken until the module is added again; an update to a version that no longer names it is taken, and says the address is no longer lent. A module may not change the field's value itself.
- A module whose request is refused because of what it may reach gets a line in its log that names `lf.reaches` and, for a module that names one, the address field of the credential the call is made with.
- A walk from a system's root whose filter listen-fire applies itself reads the whole collection on every run. `listen-fire check` now warns on one where the module says the collection holds 10,000 records or more, or does not say how many. This holds for every module, including one that declares no abilities (Airtable). Before, only a module that declared it left the filter to listen-fire got a warning, whatever the size. It is a warning, so `listen-fire check` still passes, but a program that checked with no output may now print one. Say `crm` is connected to Affinity, and a program looks for one company among its organizations:

  ```
  found = exists(crm-[o:Organization WHERE o.Name == "Acme"]->)
  ```

  `listen-fire check` prints:

  ```
  warning MOV_HOP_FILTER_ENGINE: Every run reads all of 'Organization' (about 100,000 records) to apply this WHERE.
  ```

  A walk over Slack's channels gets no warning: Slack says a workspace holds about 1,000.
- A walk no longer asks a module for a field once per record, where the module sends the field with the record. The request for a step's records now names the fields the program reads from them, and the engine reads a value that came with a record instead of calling the module. Say `chat` is connected to Slack, in a workspace of 2,500 channels:

  ```
  channel = only(chat-[ch:Channels WHERE ch.Name == "alerts"]->)
  ```

  Before, this was one call for the channels and 2,500 calls for `Name`, each answered from data the module already held, and the run failed at its limit of 2,000 calls to modules. Now it is the one call. `@lf/airtable` and `@lf/slack` send the fields they hold; Slack's `User Email`, `Mentions App` and `Sent By This App` each ask Slack, so they are still read by a call. A module that does not send fields works as before, and so does a field a module leaves out. A value that came with a record is used until the program updates, deletes or refreshes that record. No program changes meaning. For a module author: [Fields with a record](docs/contracts/adapter-protocol.md#fields-with-a-record) (adapter protocol, within version 2, additive).

### Added

- A module built as a WebAssembly component can keep state, one state for each credential and module, in the project's database (`.lf/state.db`, or the `lf` schema in Postgres). The module declares `lf.capabilities: ["state"]` and reads and writes keys with `ctx.kv`. A call gets state while it reads or writes records in a run, `check` gives reading only, and an inbound request, a replayed delivery, a subscription, a poll and a function a listen's filter calls while it judges an arrival get nothing. Neither do the calls a listen makes when a delivery makes it list its records again. A key is at most 512 bytes and a value at most 256 KiB of JSON; one state holds 10,000 keys and 16 MiB, and one call makes at most 1,000 writes and 10,000 reads. `listen-fire modules state list <credential>` shows every value, and `listen-fire modules state delete <id>` removes everything kept under that id. Deleting a credential deletes its state unless another entry holds the same id. For a credential that signs in with OAuth, plain `listen-fire credential update <name>` signs in again, as it always has, and a new sign-in now deletes the old state: add `--no-reauthorize` to edit the fields and keep it. `listen-fire remove` deletes the removed module's state first, and removes nothing when it cannot; a listen-fire built without the `wasm` feature refuses to remove a module that declares state, since it cannot delete it; `listen-fire update` between two versions that declare state leaves it in place, and an update (or an `add` of another version) to one that no longer declares state deletes it first, the same way. Values are not encrypted, so a copy of the database carries them. A store module and a Postgres database not yet set up with the current built in Postgres store keep no state: the project still runs, and a module that asks for state is refused by name. This is an addition: a module that declares nothing and a credential entry made earlier behave as before, except that `credential add` now writes one more field, `lf_state_id`, into the entry it makes (an entry without one gets it from `credential update`). `listen-fire` runs such a module, and so does a Node program that embeds listen-fire (the next entry). `docs/contracts/module-state.md` is the contract and `docs/writing-a-module.md` has a section on it.
- A Node program that embeds listen-fire runs a module that keeps state, with the same limits and refusal texts as `listen-fire` (`@listen-fire/embed`, `@listen-fire/module-kit`, `docs/contracts/module-state.md`, section "The Node host"). The program gives `createEmbeddedHost` a `moduleState` store (`get`, `entries`, `write`, `deleteState` and `deleteModule`, each naming the customer) that checks the limits inside each write, or keeps state in memory by default. The kit ships `postgresModuleState({ connect })`, which takes your pool's `connect`, and `checkModuleStateStore({ open })`, which drives a store of your own through every rule. Each connection gets a state id, kept in the credential as `lf_state_id`. Connecting a static credential again over the same module (a rotated key) keeps the values. Any other connect, an OAuth sign in again, and `disconnect` delete them first, and the call rejects when deleting fails, naming the old state id. A connection made by an earlier release gets its id the first time a module that keeps state is loaded on it, with no reconnect and no new sign in. A program that builds on the module kit alone calls `deleteModuleState` for each customer before it removes a module or updates it to one that keeps no state, and `deleteState` when a credential ends. Values are not encrypted, so keep tokens in the credential. This is an addition: a module that keeps no state loads and runs as before, and `connect` refuses a credential that names `lf_state_id`.
- The module kit hashes without Node's `crypto`, so a module that checks the signature on an inbound request can run as a WebAssembly module: SHA-256, HMAC SHA-256, a byte comparison, hex and base64 in `@listen-fire/module-kit/hashing`. `docs/writing-a-module.md` has a section on it.
- The module kit reads an inbound request without Node's `Buffer`, so a module that checks its own inbound requests (`scheme: 'module'`) can run as a WebAssembly module: `inboundRequest(...).bytes` is a `Uint8Array`. A request body reads as the same bytes as Node 24 reads it for the texts the tests run, characters above U+00FF and lone surrogates included. The kit's tests now run such a module as a component, and `docs/writing-a-module.md` says where `fromHex` and `fromBase64` are stricter than Node's.
- A module running as a WebAssembly module can make tokens and ids: `crypto.getRandomValues` and `crypto.randomUUID` work as in Node, and `Math.random` gives different numbers in each run (it used to repeat the same numbers in every run of one build). The bytes come from listen-fire through WASI's standard random interface. `docs/writing-a-module.md` has a section on it.
- A module that offers functions runs as a WebAssembly component, including one added from a registry, and `listen-fire modules test` tests it: it runs the module's own programs from `lf.kit.calls` and fails when a function is called by none of them. A module that calls no service needs no fake, and the passes that break a service's answers are reported as not applicable. A pass that broke no request, because the programs sent none of its kind (no write in a pass on writes), says `not applicable: no write was sent` instead of `pass`, for a module with records too. `docs/writing-a-module.md` shows one.
- A module may say about how many records a root collection holds, as the optional `expectedRecords` on the collection's entry point (`EntryPoint::expected_records` in the Rust kit). A rough order of magnitude is enough. Below 10,000 the check says nothing of a walk that reads the whole collection; from 10,000 it warns with the size. `@lf/slack`, `@lf/affinity` and `@lf/airtable` state one on every root collection except an Airtable table's rows.
- The catalog snapshot carries `expectedRecords` on a collection. It is optional, so the snapshot stays at contract version 3.
- Another Rust program can parse, check and run a piece of listen-fire written inside a file of its own. Say a state machine file holds the rule `when draft: count(invoice-[:Documents]->) > 0 -> ready`. The program parses the condition at its line and column of its own file, so a syntax error points there. It checks the condition knowing that `invoice` is a `<billing-[:Invoice]->>`, and learns that the condition is a `<boolean>` and that it reads the billing connection and writes nothing. It runs the condition on a supplied invoice and gets a Rust `bool`, within a ceiling on module calls and a deadline. The entries are in `listen_fire::fragment` ([`docs/embedding-fragments.md`](docs/embedding-fragments.md), [`examples/rust-fragments`](examples/rust-fragments)). A piece that waits is refused. Pieces that `fire` a function run through the new optional `Runs` host (`Hosts::runs`), which starts the run a `fire` asks for; without it a piece that fires is refused.
- A list of records is a type you can write. Before, a function could not say it took the records of a walk. Now `<crm-[:Company]->[]>` is a list of Company records, `<Co[]>` is the same with `type Co = <crm-[:Company]->>` (or a declared node's name), and a grouping is written only for a union or members that may be absent, `<(crm-[:Company]-> | null)[]>`. It is taken by a parameter, a declared return, a typed variable, a `type`, a closure's types and the key of a written record. Inside the function, a wrong field name is `MOV_UNKNOWN_PROPERTY`, and a caller handing records that lack a field the body reads is refused, as for one record:

  ```
  type Co = <crm-[:Company]->>
  function names(cs: <crm-[:Company]->[]>): <text> {
    return Text.join(map(cs, (c) => c.Name), ",")
  }
  function keep(cs: <(Co | null)[]>): <number> { return count(cs.Name) }
  ```

  `fire` judges a list of records member by member (`…parameter `cs`, item 0, takes a Note record of `crm`, and a Company record arrived`), and a fragment may supply and return one. Nothing that checked before is refused by this; a node's field still takes no list. For hosts: the program tree has one new value type member, `{ kind: "recordOf", of: TypeRef | UnionTypeRef, span }` (`packages/movement-lang/parser/ast.ts`).
- **`listen-fire modules test` judges a module that fills a role** (listen-fire 0.18). Run it on the module's folder: `listen-fire modules test role-modules/models-anthropic`. It calls the role's methods through the host's own bridge, against the module's fake vendor for `models`, `ocr` and `files`, and breaks the fake's answers one way at a time. A judge is asked its questions with the answers its block lists; a limiter is judged against a Postgres database the person gives with `--setting <name>=<address>`. A module's author declares an `lf.kit` block in `package.json` (`fake`, `settings` and `onlyReads` for a vendor role; `models` for a judge) and writes a small fake server. It ends `no failures.` (exit 0), with failures (exit 1), or with no verdict (exit 2): a limiter run with no database, or one with an `LF_ROLE_` variable set. The run replaces with `<hidden>` the value of every secret setting and the password of an address in what it prints and writes; it does not recognise a value the module changed or cut short, so read the output before pasting it into a pull request. A role module given by name is told to give its folder. [The module test kit](docs/contracts/adapter-protocol.md#a-module-that-fills-a-role) lists every case.
- The module test kit (`listen-fire modules test`) takes a delivery the module's fake makes at the moment it is sent (`lf.kit.deliveries.programs.<program>.fakeMakes`): the kit asks the fake `POST /lf-kit/deliveries/<name>` with the address the module is lent and the kit's webhook secret, and sends the headers and body it answers, so a delivery signed with the current time, or carrying a link to the kit's own address, can be tested. A delivery whose door reads the vendor first (`lf.kit.deliveries.programs.<program>.doorReads: true`, as Resend's) is judged, when that read fails and the door answers a server error, as a run that stopped before it started, and in the not signed in pass its error must name the credential; without the declaration a server error from the door fails the program. A delivery the module must refuse (`lf.kit.deliveries.refused`) passes when the door refuses it with a 4xx answer and the code `signature_invalid` (or the code its `expect` names; a 404 or a payload no listen takes is not a refusal of the signature) and nothing reaches the fake but what its `mayReach` allows. A write whose effect is the module's state (`lf.kit.stateWrites`) is judged by the state the host keeps for the kit's credential, and fails if it sends the vendor any write. `listen-fire run --webhook --json` prints the door's `status` and refusal `code` beside the error of a delivery it did not take ([adapter protocol](docs/contracts/adapter-protocol.md#a-delivery-the-fake-makes)).
- **A program that still names an adapter another module says it replaced fails `check` with `MOV_ADAPTER_RETIRED`, which names that module** (a module's manifest gains `replaces`, and the catalog snapshot's adapter entry `replaces?`). The text says to change the import and the connect to the new name and to add the credential again with `listen-fire credential add --module <package>`; `MOV_CRED_WRONG_ADAPTER` says the same when the credential belongs to the replaced module.
- **A module that declares `files` moves a file's bytes inside a run.** The call's handle stores a file (`put`) and reads one (`read`) as a stream. Files are lent where module state is lent for reading and writing: a call made inside a run. A call made while an arrival is judged, by a command, or by a method that table does not name is lent none. A call may read the files in its own arguments and the ones it stores, and a file it stores is recorded with the run that made it. `listen-fire modules show` says `moves files: yes`, and `--json` says `"movesFiles": true`. A module that fills a role and declares `files` is refused when it is installed, published or loaded. Nothing breaks for an existing module: existing modules compile unchanged.
- **A module's file streams can be proved with `listen-fire modules test`, and a module can answer `resolveFileRef` with a stored copy** (listen-fire 0.18). Each program of the test command starts from a copy of the store with the state `lf.kit.state` gives and an empty files folder, so a program never sees a file an earlier program left. A proof gets a file from the fake vendor through the module. A module that declares `files` answers `resolveFileRef` with `{ stored }`, the file value its call stored, instead of a URL. listen-fire accepts it for a file that same call stored, and reads that copy for every later need of the file in the same run, so the module is asked once a run. [Module files](docs/contracts/module-files.md) has the limits (a file is at most 104,857,600 bytes; a call stores, reads and sends at most 200 files and 1,073,741,824 bytes; a call holds 8 open) and the refusal texts. [Writing a module](docs/writing-a-module.md#move-files) is the author's side: `defineFilesModule`, `ctx.files.put` and `read`, a streaming `ctx.fetch` whose body is a function so a retry sends the whole file again, `multipartForm` and `collect`.
- **`listen-fire files collect` deletes the files nothing uses** (listen-fire 0.18; `--dry-run` lists what it would do). A stored file is kept while anything in the project's database mentions it, while the run that stored it is not over, and for 24 hours. A file nothing keeps is marked on one collection and deleted on a later collection once the wait has passed: the larger of an hour and twice the segment limit (`MOVEMENT_MAX_SEGMENT_SECONDS`, 900 seconds unless set) plus the call time limit (`callTimeout`, 600 seconds unless set), which every process on one database must set alike. A collection that cannot read the whole database fails and deletes nothing, naming the table or column, and a delete never follows a link. `listen-fire serve` and a worker's `drain` start one beside their sweep once an hour, and a database has one collector at a time. A files module deletes through the new optional method `files.delete` ([the files slot](docs/contracts/files-slot.md)); a module without it has nothing deleted, and the collection says so. A reference to a file written out as text into another system keeps nothing. [Module files](docs/contracts/module-files.md#cleaning-up) has the rule.
- **The host keeps a table of the files it stored, and a store folder has a `.writing` folder** (listen-fire 0.18). The table is `stored_file` in the SQLite state file, which listen-fire creates when it opens the file, and `lf.stored_file` in Postgres. In Postgres, migration 21 creates `lf.stored_file`, and migration 22 adds its column `condemned_at` and creates `lf.stored_file_collection`; you run them with `listen-fire connect store=@builtin/postgres`, and a host on an older schema stops and says which version it needs. The database role the host connects as must be allowed to create tables in the `lf` schema, as before. A store folder holds a `.writing` folder, where a file lives until it is whole.
- **`fire` stores the files in its arguments** (listen-fire 0.18). `fire pass_it_on(File.from("hello", "text"))` stores the bytes before the fired run can start, so the run reads them even when the vendor no longer serves them. A `fire` stores at most 200 files and 1,073,741,824 bytes, and a file that cannot be stored fails the `fire` and starts no run: `fire cannot pass the file "{name}": …`.
- **The module kit builds a module that fills the models or judge role from TypeScript** (listen-fire 0.18; `@listen-fire/module-kit` and `@listen-fire/engine-contracts`, a minor each). A package says `"lf": { "role": "models" }` (or `"judge"`), and `lf-build-component` builds it against that role's world. [Writing a module](docs/writing-a-module.md#a-models-or-judge-module-in-typescript) walks through one.
- **`listen-fire check` reads the externals folder before it looks at the models role** (listen-fire 0.18). An external entry that cannot be read is now reported even when the program also names a credential the project lacks, where only the missing credential was. A check that passed still passes.
- **A module may fill the judge role: `judge=@lf/model`** (listen-fire 0.18). When a fuzzy write finds several candidates, it asks one model which one is the record, through the project's models role, so it holds no key and needs no Node. Install it with `listen-fire add judge=@lf/model` and write `core: { judge: "@lf/model" }`. It is the judge `@listen-fire/judge-llm` was.
- **`listen-fire check` loads an installed judge and asks nothing of the models role; `listen-fire --contract-judge-slot` serves it to the judge slot's conformance cases** (listen-fire 0.18).
- **listen-fire runs an installed module in the limiter, models and judge roles only** (listen-fire 0.18). A module that fills any other role is still refused as it is run, and the refusal names those three.
- **A judge's model calls are charged to the run that asked, and capped by its budget** (listen-fire 0.18). listen-fire checks the run's cost cap before each call, so a judgment can pass the cap by the calls already in flight, at most 4. A run over its cap is parked, as after any model call.
- **A judgment ends by one deadline, 615 seconds, counted from when the judgment gets its turn** (listen-fire 0.18). When it passes, calls the judge asked that have not started are not made, and calls running end on their own. A call that ends after the judgment is charged to the run if the run is still open, and otherwise leaves one line on the error output with its model and its cost. The next judgment goes to a fresh copy of the judge, and a model call the old copy asks for after that is not made. A judge that computes without pause holds the other runs' judgments until its own judgment's deadline passes, and then listen-fire stops it.
- **An installed judge is sent one judgment at a time** (listen-fire 0.18). A second run's judgment waits for the first. At most 8 asked calls are in flight at once in the process, and one judge copy may have at most 4 of them. An ask over the 8 waits for a place.
- **An installed module's log lines are written to the error output after each of its calls, and none are kept** (listen-fire 0.18), as an adapter's are.
- **What a judge module is told of a failed model call it asked for** (listen-fire 0.18): the models module's own text, which names no key and no base address. A 401 from Anthropic is `the Anthropic API answered 401 to the api_key setting`, with nothing of the vendor's body.
- **A judge module may ask the models role** (listen-fire 0.18). A module that fills the judge role and declares `models` in `lf.capabilities` hands the host one model request through `lf:module/host-models@0.1.0`; the host makes the call through the project's models role and answers what the models door answers. A judge may ask only while the host waits for its answer. The host makes each asked call for the run the judgment is for: it writes that run's id on the request, checks the run's budget first as for an ordinary model call (a spent budget refuses the call with the same text, and the run ends as a run over its cost cap), and charges the call's cost to the run itself, once. The judge reports no cost of the calls it asked; a cost it reports of its own is read as a cost line is anywhere, and a malformed one declines the judgment. The judgment is answered only after every call it asked has ended, or when its deadline passes. A request over 4 MiB and a fifth call in flight from one instance are refused. The kit's `componentModels` no longer hands the judge a call's cost. Any other module that declares `models` is refused (`MODULE_CAPABILITY_NOT_LENT`). The module kit builds such a judge and gives it `componentModels`. See [a module that fills a role](docs/contracts/role-modules.md).
- **A module may fill the models role** (listen-fire 0.18). `models=@lf/anthropic`, `models=@lf/openai` and `models=@lf/gemini` are installed with `listen-fire add` and named under `core: { models: … }`. Their web requests go only to the hosts their manifest names and to the origin (scheme, host and port) of the install's `base_url_override`, which `listen-fire connect` now asks: an override that names a local proxy lends that proxy's port, not every service on its host. A request anywhere else fails naming its host, and its port when it has one (`this module may not reach 127.0.0.1:9000: the host refused the request`). Calls from runs in flight at once overlap on one loaded copy, each ends at 600 seconds, and each is counted under the limits the module declares, keyed by the module and its secrets entry. Calls to a models module run as a process are now counted under the limits it declares too. `listen-fire --contract-models-slot` serves the project's models module to the slot's conformance cases. A module added and not connected is refused before any run, with the command to connect it (`ROLE_MODULE_NOT_READY`). A models module is trusted with the key of every project that connects it, and one loaded copy answers every call from that project. A call that passes its time limit fails with `the module did not answer within 600s`. Its copy takes no new call and is stopped when its other calls end, so the request the call sent goes on until then, and a retry, which starts in a fresh copy, can run beside it for that long. A vendor that reports no token counts gives a call with usage zero. A module that fills the store or any other role but the limiter, models and judge is still refused as it is run, and the refusal names those three.
- **A module may fill the limiter role, and declare the capability `connect`** (listen-fire 0.18). A module whose manifest says `"role": "limiter"` and whose file exports `lf:module/limiter@0.1.0` is run, kept for the life of the process and sent the limiter slot's methods. With `connect` in `lf.capabilities` it is lent byte connections, and TLS, to the address in a setting that declares `address`, and nowhere else. `lf_tls_roots` names a PEM file of the certificate authorities that check its TLS. A module that fills any other role can still only be added and stored. New refusals: `MODULE_CAPABILITY_NOT_LENT`, `ADDRESS_SETTING_INVALID`, `TLS_ROOTS_INVALID`, `LIMITER_NODE_RETIRED`. See [a module that fills a role](docs/contracts/role-modules.md) and [the lent connection](docs/contracts/lent-connection.md).

### Fixed

- `listen-fire modules test`: a fake now sees the address your module asked at as its `Host`, so the absolute links it answers with lead back through the test's proxy; before, a module that refuses a link outside its API base (GitHub's notifications) failed its read. A `--live` run is unchanged.
- An unknown type name in a list no longer gets a "did you mean" that offers the name you wrote back. It suggests a name in scope, as `did you mean 'Mo'?` for `Mon`.
- A field read off a list of records now reaches every record in it. Before, `count(xs.Name)` answered 0 when `xs = [[company]]` (a list of lists) or `xs = [company, null]` (a list with an absent member), where `listen-fire check` types `xs.Name` as a list of the names. A walk off such a list (`xs-[:Comments]->`) starts from every record too.
- A run whose limiter is a process module could wait for ever while it started, when an external's start called the limiter (`listen-fire drain --until-idle` never ended). It no longer does: two reads of a module's manifest at the same moment each ask the module, and neither waits on the other.
- A write with several near matches always created a new record under `listen-fire` from 0.16.0, even with a judge installed. From 0.18.0 the judge's pick is honoured. So on a host with a judge installed, a near name now updates the existing record where it used to make a second one. For example, a write to Attio by a `unique by (FUZZY …)` key, whose name only comes near a company already there, now updates that company when the judge picks it. `match … unique by` binds the judge's pick the same way, where it always took its miss branch. Each such write or match makes one model call through the judge. With no judge installed nothing changes, except that `listen-fire runs show` says the judge could not be asked: `create … (judge unavailable: <why>; created rather than merged)`. A judge that fails, or answers a candidate it was not offered, is noted the same way. A judge that says it could not judge is noted the same way too, even when it also names a candidate. A judge's message past 1 KB is cut where the engine reads it, so the note keeps its ending. Why it never worked: the judge was handed the write and its candidates in the engine's internal encoding, and its answer came back in that encoding, which the engine could not read. Hosts that embed the engine were not affected. This is a fix, not a break: the judge now does what it was always documented to do.
- **`listen-fire catalog` lends a module the state `check` lends: read only, each credential its own** (and so do `catalog <address>`, `upgrade` and the language server). Before, a module whose description reads its state could not be described there, and `listen-fire modules test` failed on it.
- **A `/hooks` delivery past the 64 places is kept even when its sender hangs up at once** (`serve`; released before). Before, the queued delivery was kept inside its request, so a sender that hung up within a few milliseconds dropped it before it was kept, and it left no trace. Now it is kept in a task of its own, as a delivery that runs at once is.
- **A setting of characters that show nothing is no value** (released before). A zero width space, joiner or non joiner, a word joiner or a byte order mark, alone or with white space, now counts as no value, as white space does, so a module that needs that setting is not ready.
- **A time limit that is not whole seconds is named as it was set** (released before). A `callTimeout` or `startTimeout` of 0.3 now reads `within 0.3s`, where it read `within 0s`.
- **A lent connection closed because its copy trapped says so** (released before): `this connection was closed by listen-fire: the module's copy trapped`. Before, after a call on that copy had passed its deadline, it read as closed for the time limit.
- **Stopping `serve` waits for the runs its webhooks started** (`serve`, the `/hooks/…` door; released before). Before, SIGTERM or Ctrl-C ended `serve` at once. A run a webhook had started was left `running`, and after a restart it failed `worker lost: lease lapsed`. Its delivery was marked as run, so neither the queue nor a sender's redelivery ran it again, and its records were never written. Now a stop takes no new delivery: one that arrives meanwhile is answered 503, so its sender delivers it again. The whole stop has one budget, 25 seconds (`LF_SERVE_STOP_WAIT_MS` sets another, in whole milliseconds; see [Stopping `serve`](docs/getting-started-lf.md#stopping-serve)). The runs in flight are waited for, at most 20 seconds of it. A second SIGTERM or Ctrl-C ends that wait at once. `serve` then prints one line for each run still running: `run <id> was cut off by the stop: it had not ended 20s after listen-fire was asked to stop`. The releases to a limiter module are waited for next, for what is left of the budget and at least 3 seconds, and the externals are stopped last. A run cut off is not run again by itself: after a restart it fails `worker lost: lease lapsed`, and `listen-fire runs rerun <id>` runs it again. A run the drain was running when the stop came is cut off at once, as before.
- **A webhook's runs go on after its sender stops waiting** (`serve`, the `/hooks/…` door; released before). Before, a sender that closed its connection while a run waited on a module dropped the run. The run then lost its lease and failed `worker lost: lease lapsed` a minute later, and its records were never written. The delivery now runs in a task of its own, and the sender still gets the list of runs when it waits for them. At most 64 deliveries from this door run at once. A delivery that arrives when 64 are running is queued, answered with the list of rows it queued as under `--doors-only`, and run by the server's drain. When all 64 are held by slow runs, later deliveries wait in that queue, and the drain runs them one at a time.
- **A module's code stops soon after its call passes its deadline** (every installed module: adapters, models, judge and limiter; released before for adapters). Before, the host stopped waiting but the code ran on, for ever if it waited now and then. An adapter's code ran on `serve`'s own thread. Now the caller of the late call is told it timed out, and the copy of the module that call ran on takes no new call. The other calls still running on that copy are left to finish, each by its own answer or its own deadline. The copy is stopped as soon as the last of them ends, so the late call's code runs on until then at most. A module state write from it is refused. A web request from it is refused too when the host lent the call an id, which today only the module test kit does: a request already waiting for its answer is cut at the deadline, and a new one fails with `listen-fire refused this request: the call it was made for has ended`. Elsewhere, in `serve` and `run`, the late call can still send a web request until its copy stops. Connections the copy holds close when it ends. Code that computes for a whole deadline without once waiting is interrupted at once, and the calls on its copy fail with it. At most two such copies of one module are left to finish; when a third would be, the oldest is stopped at once.
  - After a call times out, the module's next call starts in a fresh copy, so anything the module kept in memory between calls is gone. What it kept through listen-fire's module state is not affected.
- **A judge's copy is stopped as soon as it is replaced** (a judge module whose judgment went unanswered). Before, the old copy ran on until its own 610 second deadline, beside the fresh copy and on the same thread.
- **Only listen-fire decides that it gave up on a module's call** (a judge module that asks a model, a models module, every installed module). Before, a judge that fired its model calls and then answered an error with the code `unanswered`, `transport` or another code listen-fire keeps for itself was taken as a judge listen-fire had stopped waiting for: its calls ran on uncharged (four calls the vendor billed, a run charged 0) and its copy was retired and made again. Now any answer or error a module gives is an answer: listen-fire waits for the calls its judge asked, charges them to the run, and keeps the copy. Only the deadline listen-fire holds a call to, or a cancelled run, retires the copy. A module's error with one of listen-fire's own codes is passed on as `module_error`, with the module's text.
  - A model call a judge asked for that still runs as listen-fire exits leaves one line on the error output, naming the judge and the run: `listen-fire: warning: a model call the judge module judge=@acme/asker asked for the run 3f… was still running when listen-fire exited; its cost is on no run because listen-fire exited before it ended`. listen-fire does not wait for it.
  - `--contract-judge-slot` says the cost of the model calls a judge asked for when the judge then fails or answers a malformed cost, so no answer carries them: `listen-fire: warning: the judge module judge=@acme/asker answered judge.arbitrate with an error after the model calls it asked for ended; no run takes their cost: [{"microdollars":104,"label":"model:claude-sonnet-5"}]`.
- **A judge is charged each model call it asked for once** (a judge module that declares `models`). The host's answer to a judge's model call no longer carries `cost`: the host charges it to the run itself, so a judge that copied what it was handed onto its own answer had the call charged twice. Token counts are still handed back. A judge's own cost lines are still its extra cost, checked and added once.
- **No cost a module reports can stop listen-fire or turn a run's cost negative.** One cost line is at most 1,000,000,000,000 microdollars, one million dollars; a line over it is malformed, by one rule wherever a module reports a cost (a models module, a judge's own cost, OCR, a plugin's `costMicrodollars`, an adapter's `cost`). A models module's or a judge's malformed line fails its call, as before: `… models.call answered a malformed cost: a line of more than 1000000000000 microdollars, the most one cost line may be`. An adapter's malformed line is dropped, as a negative one was; a plugin's fails its call. Every sum of costs stops at the most a cost holds. Before, two lines of 5 × 10^18 microdollars each stopped the run with a panic and left it running.
- **A limiter that does not answer holds up only the calls that wait on it, and for 30 seconds once** (a limiter module, `limiter=@lf/postgres` included). Before, every limiter call stood listen-fire's own thread still, so with the database silent `serve` did not start serving for minutes and its doors did not answer, and each queued call waited its own 30 seconds. Now a call made from listen-fire's own thread is awaited, so the process's other work goes on, and after one call ends unanswered every call in the next 30 seconds (35 for a loaded module such as `limiter=@lf/postgres`) is not sent and fails at once as a fault that may be tried again. A release made when a call lets its permit go is handed to listen-fire's runtime to send, so the code letting it go does not wait for it. Before the process exits, it releases the places the limits door holds for calls still in flight, then waits for every release still on its way, at most the limiter client's own limit, and names in one line a limiter whose releases were not answered by then: without that wait, `run --event` and `drain` exited before their last release was sent, and with a limit of one at a time the next run waited up to 15 minutes, saying nothing. A call told to wait more than 5 seconds for a place now says so in one line, with the limit and the length of the wait. A release in that time is not sent: the permit's place lapses at its `holdMs`, and listen-fire logs it. A throttle in that time is not sent either: the vendor's hold is not recorded, listen-fire logs it, and the vendor's reply is still returned. listen-fire waits 5 seconds past a loaded module's own 30 second time limit, so it never sends the module a call while the last one still runs there. A `serve` whose session calls a module as it opens still stops after those 30 seconds, naming the limiter. See [a module that fills a role](docs/contracts/role-modules.md).
- **A wait a module names no longer stops listen-fire, and holds a caller for 120 seconds at most** (the limits door, and a module's `retryAfter`). Before, a module's `{ op: "throttle", retryAfterMs }` at the limits door took any number: about 2.5 × 10^14 or more stopped the worker when the limiter was a module (a panic), and less held every call as that credential, across the fleet, for up to thousands of years. Now any wait a module or a vendor names is held for 1 second at least and 120 seconds at most, as the module kit's `vendorWaitMs` already did (both bounds in `vendor-wait.json`, which both languages' tests read), and the next entry says how one is read. A module's `resendWindowSeconds` past the year 9999 now fails its call rather than the worker.
- **The Postgres limiter module's first time setup is one statement** (`limiter=@lf/postgres`), so a worker stopped while setting up no longer blocks the others: no round trip to the client falls inside its transaction, and a worker waiting for another's setup waits 9 seconds, under the 10 second statement limit, and is refused naming setup.
- **The Postgres limiter module sets its tables up again after they are dropped, and refuses a table of another shape by name.** A `limits` or `throttles` table with other columns, or a view of that name, is refused as `bad_settings` naming it, before any change. Before, a dropped schema failed every call until another process set it up.
- **A wait a vendor or a module names is read by one rule everywhere** (the limits door's `retryAfterMs`, a module answer's `retryAfter`, a vendor's `Retry-After`; the TypeScript kit and engine too). A number of at least 0, whole or not, or for a header an HTTP date, is held to 1 to 120 seconds; a date already past is 1 second. Absent or `null` names no wait. Anything else cannot be read (a negative number, text, an object): the door refuses it as `bad_request`, as it does a throttle that names none, and a module's answer or a vendor's header is logged once and taken as 1 second, where before it was dropped without a word (a module's `retryAfter` of `-1` or `"5"`) or read as a date (a header of `-1`). The TypeScript host used to fail a module's whole answer for such a `retryAfter`; it now holds the call for 1 second and keeps the answer. A module's own function for a wait it states outside `Retry-After` (`askedWaitSeconds`) is read the same way. The door now takes `0` and `1.5` as 1 second, where it refused them, and a module's `retryAfter: null` names no wait, where the Rust host read it as unreadable and held 1 second on every call. The cases are `engine-contracts/conformance/vendor-wait.json`, which both languages' tests read.
  - A module's `askedWaitSeconds` that returns NaN or a negative number now holds the key for 1 second, where it held nothing.
- **A throttle or a release at the Postgres limiter module waits up to the statement limit for a row another session holds** (10 seconds), where it gave up after 500 ms and the vendor's hold or the permit's release was lost. An `acquire` still gives up after 500 ms.
- **`drain --max-seconds` refuses a value it cannot count to** (one past what the clock holds, such as `18446744073709551615`), by name, where it panicked.
- **A model reply whose stream is cut before its stop reason is no longer returned as a finished reply** (the models role module `models=@lf/anthropic`). Before, a connection that closed after the reply began and before its stop reason returned the text received so far, not marked truncated. Now the cut is a connection error: the request is retried, and a stream cut every time fails the call with `the model stream ended before the reply's stop reason`.

## [0.17.2] - 2026-12-12

A patch of the 0.17 key with one fix: `listen-fire` no longer writes a file outside its file store's folder when a module names the file with `..` or a path. **Which pins it reads:** `0.17.x`, as 0.17.1 did. It drops no pins, and no program that checked clean on 0.17.1 is refused.

### Fixed

- A file a plugin module answers is stored under a safe name on disk: `/`, `\` and control characters in its name are replaced or dropped, `.` and `..` become `file`, and a name over 200 bytes is cut, keeping its extension. The name the file carries (what a write to another system receives) is unchanged. A file stored earlier under a name that had already escaped the store's folder, or under an empty name, can no longer be read back. A tenant name holding a `/` is refused on the files slot. Before this, a module could answer a file named `../../x.txt` and `listen-fire` would write it, and overwrite a file already there, outside the store's folder.

## [0.17.1] - 2026-12-12

A patch of the 0.17 key. It lets a program handle a write a system refused, narrows a value that is one of several records by a field, makes `type` name any type, and fixes the faults under Fixed. **Which pins it reads:** `0.17.x`, as 0.17.0 did. It drops no pins. **Three programs that checked clean on 0.17.0 are refused now**, each narrow and each named below: a written text compared with a value that can never hold it (`MOV_ENUM_UNKNOWN_VALUE`), a list whose members may be absent under a type such as `<number[]>`, and a mixed list held by a name and then used where one type is declared (`MOV_BINDING_TYPE`).

### Added

- `type` names any type, as TypeScript's alias does: `type Score = <number | null>`, then `<Score>` or `<Score[]>` wherever `<number | null>` written in place goes. That is:
  - a parameter, a return, a typed variable, a list's member, and a closure's types;
  - a record's key (one that may be absent is written `a?:`, as in place);
  - a union of records (an alias of a record type);
  - an `is` test (an alias of a record type or a node);
  - where a node's own name goes (`graph<Dl>`, `extract(content, Dl)`, `node X extends Dl`, a listen's landing `<Dl>`): an alias of a declared node is that node, and an alias of anything else is refused there as before;
  - a node's or an extraction's field: an alias of a primitive or of text choices fits, and an alias of a list or a record is refused there, as the list or record written in place is.
- A `type` may name a list, a record written out, a record by path, a union of records, a field's type by path, or another `type`. A `type` that names itself, directly or through others, is refused (`MOV_TYPE_ALIAS_CYCLE`).
- An `if` comparing a field with a written text narrows a value that is one of several records, as TypeScript narrows a discriminated union. Inside `if (r.Kind == "Hold") { … }` the value is the records whose `Kind` may be `"Hold"`, so their own fields read as declared. In the `else`, and below an arm that leaves, it is the rest. The field is one every record has, typed as written text choices in each. `!=`, `&&`, `||` and `!` compose as a test of `null` does. It narrows wherever a test of `null` does: the arms of a conditional (`r.Kind == "Hold" ? r.Rule : ""`) and the operand after `&&` or `||` too. A refused write's `why` is narrowed so by its `Kind`.
- A program may handle a write the system refused (0.17.1, under the 0.17 key: a program pinned to 0.17.0 runs as written). Say a deal is under legal hold and the CRM refuses to close it: `write deal { Stage: "Closed" } else (why) { … }` runs the block instead of failing the run, and the program can file a request with legal. The write is a statement or a bound one (`d = write … else (why) { … }`; `d` is then the record, or absent when the block ran and finished). `why` has `Kind`, `Message` (the module's sentence) and the fields of the kind the module refused with; compare `why.Kind` with a kind's name to read that kind's own fields. A module declares the refusals of each record type (`refusals` on its descriptor). A handler on a type that declares none, or on a write whose record type the checker cannot tell, is refused (`MOV_WRITE_REFUSAL_UNDECLARED`), whether the write's target is a name or a path (`write m.k { … } else (why) { … }`); a target that already drew its own error is not refused a second time. So is a handler on a write written inside a call's arguments (`MOV_WRITE_REFUSAL_IN_CALL`: bind the write first), and one on a write whose record may be one of several types (`MOV_WRITE_REFUSAL_TYPE_UNKNOWN`). The engine hands the handler only a refusal of the last create or update the write makes, with a kind the type declares. A refusal of any other kind fails the run, `MOVENG_WRITE_REFUSAL_UNDECLARED`, naming the module and the kind. A write with no handler fails as before, and its failure now names the kind. A run that waits inside a handler resumes inside it and does not send the refused write again. A dry run never asks the system, so a handler never runs in one. Why: a failed run was the only answer to a refusal a program could have acted on. The handbook's writes chapter shows it.
- For module authors: a module declares each refusal on the record type (`refusals: [{ kind, description, fields }]`) and throws `WriteRefusedError` (TypeScript) or `ModuleError::write_refused` (Rust) from `createRecord` or `updateRecord`, only when nothing changed in the system. The kit's conformance test now fails a module that refuses with a kind it never declares, judged against its own description for every record type. A module that already carried a member named `refusals` in a description is read by that test. `@lf/airtable` refuses a select option the field lacks as `UnknownOption { Field, Option }`.
- For tool and host authors, all optional members, so no contract version moves:
  - `refusals` on an instance schema (a 0.17.0 tool refuses a catalog snapshot that holds it, [catalog-snapshot.md](docs/contracts/catalog-snapshot.md));
  - `detail.code` on every coded adapter failure, and `detail.refusal` (`{ kind, message, fields }`) beside it, which a host copies from the module and judges nothing of ([embedding.md](docs/embedding.md));
  - `refusedBy` on the engine's failure for an undeclared kind;
  - `refused` on a `write` trace entry (`outcome: "failed"`, traced at every recording option, only for a write whose handler took the refusal);
  - `writeRefused { kind, recordType }` in `listen-fire`'s `--json`;
  - a write's span, which now covers its handler.

  Public Rust fields added: `ModuleError.refusal` and `AdapterError.refusal` (a struct literal of either needs the field; their constructors do not), `InstanceSchema.refusals`, `Description.refusals`, `RunOutcome.write_refused`, `RunFailure.refused`.
- A grouping, `<(number | null)[]>`: a list whose members may be absent.
- `| null` after a record type written out (`<{ a: number } | null>`) and after a union of records, on a parameter, a return and a typed variable.
- Written choices in place: `s: <"Seed" | "Series A"> = …`, on a parameter, a return and a typed variable. `type Thesis = <"Seed" | "Series A">` means what it did.
- Under a declared type, a conditional remembers a null test: `s: <S> = o == null ? "Seed" : o` checks clean, as it does with no declared type. So does `!=` with the arms swapped, and the same conditional as an argument typed `<S>`. An arm the test does not prove is still refused.
- A field is read off a parenthesised value: `(a ?? b).Name`, or `(a ?? b)?.Name`. It means what holding the value in a name and reading the field off that name means: a record a system holds is read through the system, a list of records gives each record's field, and `?.` answers absent for an absent value. A field is read off a call's answer (`owners.ownerOf(x).Name`) the same way. A call or a walk after the parenthesis is still refused.
- The description's legend names refusals: `refuses K { fields } a write of the record may be refused as K`.

### Fixed

- A `type` written inside a function checked clean and then failed the run: the engine has never run that statement (`MOVENG_UNSUPPORTED`, in 0.17.0 too). The checker now refuses it (`MOV_TYPE_NOT_AT_FILE_LEVEL`) and says to move the line to the top of the file.
- `type Ns = <number[]>` then `<Ns | null>` checked clean, and so did `<S | null>` over a `type S = <number | null>`, and a record's key typed by an alias that may be absent (`{ a: S }`), though each is refused written in place. Each is refused now, with what the alias names (a list is never absent; a type takes one `| null`; a key that may be left out is `a?:`).
- A list of text choices holding `null` (`["A", null]` into `<Stage[]>`) was taken, though `<text[]>` refuses it. It is refused now; `<(Stage | null)[]>` takes it.
- A chain of 17 aliases ending at a node (`type A1 = <A2>`, …, `type A17 = <Deal>`) was refused at `graph<A1>` with `'A1' is a declared type`. A chain the engine met past the same bound drew a message about an alias naming itself. The checker and the engine now hold to one bound, 16 aliases. The checker refuses a chain past it where it starts (`MOV_TYPE_ALIAS_CHAIN_TOO_LONG`), naming the first alias.
- `e: <text> = [1, null]` checked clean, though `e: <text> = [1, 2]` was refused: a `null` member hid the list's type from a typed variable. It is refused now.
- A typed variable took a list whose members share no type, whatever it declared: `v: <number[]> = [1, "a"]` checked clean, as an argument and a `return` did not. It is refused now, as there.
- `[null]` did not fit `<(number | null)[]>`, though `[1, null]` did. It fits now, as TypeScript's `null[]` does.
- A union of declared nodes took a record only of its own nodes: `take(x)` with `take(w: <A2 | B2>)` and `x: <A1 | B1>`, nodes of the same fields, was refused, though a declared node takes any record that carries its fields. A record now fits such a union where it fits one of its nodes, and one of several records where each of them does.
- A written text compared (`==`, `!=`, or an ordering) with a value that is one of several closed sets of choices, none of which admits it, checked clean though the comparison could never be true. It is refused now (`MOV_ENUM_UNKNOWN_VALUE`), as a text compared with one set of choices always was, and as TypeScript refuses it. This reaches:
  - a field of a value that is one of several records (`r.Kind == "Frozen"`, where `r: <Hold | Trans>` and each node's `Kind` is one text);
  - a copy of that field (`k = r.Kind`);
  - a conditional over two sets of choices (`(c ? a : b) == "Z"`);
  - a value an earlier test already narrowed (`if (r.Kind != "Hold") { return 0 }` then `r.Kind == "Trans"`, whose message names that test);
  - a narrowed field passed where a list of texts is searched (`List.includes(["Frozen"], x.Kind)` draws a warning).

  A union that includes plain `text` or an open set of choices is not checked.
- An alias in an `is` test was not read: `x is <L>` with `type L = <number[]>` checked clean, and the engine's test was always false. An alias of a record type or a node now tests as that type does; an alias of anything an `is` test does not take in place is refused (`MOV_UNKNOWN_TYPE_NAME`).

- Starting a run of a program that holds a deeply nested map, such as `{ a: { a: { a: … } } }`, took twice as long with each level (new in 0.17.0; 0.18 s at 16 levels, 3.9 s at 20, never finishing at 30). The type saved beside each variable repeated the inner map's type twice per level. A type too large to save (past 10,000 parts, about 12 levels) is now left unsaved. Starting then takes 2 ms at 16 levels. One consequence: when the run later parks, a value of such a type has no saved type. A resume then checks the whole program text afresh where code ahead names that value. An error in an edited program that a resume would otherwise forgive, in code the run has passed, then refuses the resume.

### Changed

- A refusal of a value that may be absent names the function when the value is a call's answer: `'early' may answer nothing`, where it said `this value may be absent`. It reads so for a typed variable, an argument and a `return`, for a field read off the answer (`f(x).Name`), and for arithmetic on it. The code and the remedy are unchanged.
- A walk the engine limits stops asking a module for pages once it has the records its `LIMIT` needs. It does so only when all of these hold:
  - the module reads page by page (`iterateRelatedPage`);
  - the `LIMIT` is a number, zero or more;
  - the edge declares no count (it does not say it holds one record, or one or none);
  - the walk has no `ORDER BY`, or its `ORDER BY` is a plain field of the records walked to and the edge's declared natural order, the same field and the same direction, on a field declared a number that is never absent, where the edge is described and leads to one type of record.

  It stops whether or not the `LIMIT` was sent to the module. The records answered do not change: the walk answers what reading every page answers. A failure on a page the engine no longer asks for no longer fails the run. Attio is read page by page and declares no natural order, so no bundled walk stops early yet and bundled walks cost what they cost in 0.17.0. A module that reads page by page and declares a natural order must return its pages in that order.
- A recorded run's trace says how many pages a walk read: the walk's `block` entry gains `pages` when its module is read page by page, and `listen-fire runs show` prints it (`read in 1 page`).
- A timestamp as Postgres prints it, `2026-03-12 10:00:30+01` (an offset of hours alone), was read as its date and nothing else: `DateTime.parse` answered midnight, and a sort, a total or a comparison found no instant in it. It is now read as the instant, the same as `2026-03-12T10:00:30+01:00`.
- A break in a patch: a list whose members may be absent, such as `[1, null, 3]`, no longer fits `<number[]>` in a typed variable, an argument or a `return`. 0.17.0 took it, though the engine already refused it as a fired run's argument. Declare `<(number | null)[]>`, or keep the members that are present, `filter(xs, (x) => x != null)`. It is narrow. No program in this repository or its examples wrote one. A write's field and a module function's argument still take it.
- A break in a patch: a mixed list held by a name is refused where one type is declared. `w = [1, "a"]` then `v: <text> = w`, or `a: <number[]> = w`, checked clean on 0.17.0. Each is now `MOV_BINDING_TYPE` (`'v' is declared text, but this is [number, text]`).
- A conditional under a declared type that has an arm that does not fit draws another code. `s: <S> = o == null ? t : o` with `t` any text draws `MOV_ENUM_PLAIN_TEXT` where 0.17.0 drew `MOV_BRAND_REQUIRED`, and with `q` a set of choices that is not `S`'s it draws `MOV_ENUM_UNKNOWN_VALUE` where 0.17.0 drew `MOV_BINDING_TYPE`. A tool that keys on codes reads the new ones.
- A name whose value drew an error and has no type draws no second diagnostic where it is used. `u = nosuch(1)` then `write u { … }` drew the unknown function and then `MOV_INTERNAL_UNTYPED_BINDING`; it draws the first alone. A name whose value still has a type is judged by it, as before.

## [0.17.0] - 2026-12-11

A new compatibility key, and the release that adds the `fire` statement, names every built in function for the type it works on, lets a module say how many records an edge holds, removes `ai(…)`, refuses plain text and numbers where an option or a date is taken (a variable may now declare its type, `s: <Thesis> = …`), installs modules from a registry (`add`, `install`, `update`, `remove` and `lf.lock`), publishes a module to a registry (`modules publish`) and runs Airtable as a WebAssembly component. **Which pins it reads:** `0.17.x` only; a project or automation pinned to `0.16.x` is refused by name ("validate it under 0.17.0 and upgrade it") and keeps running on a 0.16 engine. A run that is waiting under a 0.16 pin is refused by name when it resumes (`MOVENG_LANGUAGE_VERSION`). **To upgrade:** check the program under 0.17 (`listen-fire upgrade --check` writes nothing) and change each line its errors name, each of which carries its code and the replacement to write; an agent or a person can do this from the errors and the guide. `listen-fire upgrade` applies only the rewrites that cannot change what a program means, `--all` applies the rest (each message says why it was not applied unasked), and it leaves alone what has no rewrite. The pin moves only when no file has an error and no upgrade warning without a rewrite stands. See [`docs/language/migrating-to-0.17.md`](docs/language/migrating-to-0.17.md), whose sections the breaks below name.

- **Breaking, from 0.17.0: every built in function is named for the type it works on** (guide, section 3). `List.sum`, `List.avg`, `List.min` and `List.max` are `Number.sum`, `Number.average`, `Number.smallest` and `Number.largest`, and `Date.earliest`, `Date.latest`, `DateTime.earliest` and `DateTime.latest` are new; `sort` is `Number.sort`, `Text.sort`, `Date.sort` or `DateTime.sort`; `Number.round(x, places)` is `Number.toPrecision(x, places)` and `Number.round(x)` takes one number; `Text.length` takes text, and a list is counted with `count(xs)`; `Text.from`, `Date.from` and `DateTime.from` are retired for `Number.toText`, `Boolean.toText`, `Date.format`, `DateTime.toIso`, `DateTime.parse`, `DateTime.toDate` and `DateTime.format`; `Text.concat`, `Text.join`, `File.from`, `fail`, `Number.parse`, `Date.addDays`, `Date.daysBetween`, `Date.format`, `DateTime.at` and `DateTime.toIso` each take one type. A call the old way is refused (`MOV_V5_SPELLING`, `MOV_BUILTIN_ARG_TYPE`) with its rewrite, and a value the checker cannot type is refused by the narrowed functions, with no rewrite. `listen-fire upgrade` applies a rewrite unasked where the old call answered what the new one does, with `--all` where it did not, and never where the old answer was a fault with no one right replacement. Waiting for `--all`: `TONUMBER(t)` and the four folds over numbers (`List.sum`, `List.avg`, `List.min`, `List.max`), which differ for an absent member or one that is no number; a number or boolean written as text (`Text.from`, and one handed to `Text.concat`, `Text.join`, `File.from` or `fail`), where a field holding empty text was written as empty text; the length of a list (`length`, `LENGTH`, `Text.length`) counted with `count`, which answers 1 for a list field holding empty text; the sort of numbers; `List.min` and `List.max` over dates (the old call never answered a date); `Number.round(x, 2)` (it ignored the 2); a date written as text (`Text.from(<date>)`, and a date handed to `Text.concat`, `Text.join`, `fail` or `File.from`), because a date field holding empty text was written as empty text and `Date.format` answers absent for it; a date and time written as text, because `DateTime.toIso` writes UTC; the sort of dates and of date and times; and `Date.from` or `DateTime.from` of a value that is already a date, because a date field with no readable date answered absent and is now handed on as held. Why: a function that quietly does something different for each type it is handed is where unexpected behaviour hides. `List.min` over dates checked clean and answered absent every time, `List.sum` over text answered 0, and `Number.round(x, 2)` ignored the 2.
- **Breaking, from 0.17.0: `ai(…)` is removed** (guide, section 4). A call is refused once (`MOV_V5_SPELLING`), with no rewrite, and `listen-fire upgrade` holds the pin. Declare a node whose described field is what you want and read it with `extractOne([…], Node)?.Field`, or write the text yourself. Why: its model saw only the prompt's text, where extraction is given the data and a declared shape, and checks what comes back.
- **Breaking, from 0.17.0: a host's plain model entry is gone** (guide, section 14). `ai(…)` was the only program that used it, so under 0.17 nothing could call it. A host deletes `llm.client` from what it passes the engine, and `pricedModels({ client, extractCall })` is `pricedModels({ extractCall })`. A TypeScript host that writes its `llm` object as a literal and still passes `client` gets a type error; one that builds the object in a variable gets none, and the engine never calls `client`. For `@listen-fire/anthropic`, `makeAnthropicLlmClient` is gone and `makeAnthropicExtractCallClient` stays. The Rust embed's `ModelCall` carries its prompt as `blocks`, with no `Prompt` type, and a models module's `llm.extractCall.call` is untouched. Extraction was never on the plain entry, so nothing a program does changes. Why: an entry no program can reach is an interface a host has to fill and nothing exercises.
- **Breaking, from 0.17.0: an edge says how many records it holds, and the checker types a read by it** (guide, sections 5 and 13). A module declares `cardinality: 'many'` (any number, the default), `'one'` (one or none) or `'one'` with `neverEmpty: true` (exactly one). A read over many is a list, empty for none; over one or none it is a value that may be absent and needs `?.`; over exactly one it is the plain value. `"${m-[:Sender]->.Name}"` over an edge that may be empty is refused (`MOV_ABSENT_REQUIRED`) and `listen-fire upgrade` writes `?.` unasked; over an edge that holds many it is refused (`MOV_TEXT_PART_LIST`) and `--all` writes `only(…)?.Name`. A walk of several hops holds many if any hop does, and a `WHERE` or `LIMIT` makes an exactly one edge one or none. A walk off a record held by name is counted by the type the catalog says the edge's far end is, not by a type the module stamps on the record. The engine now fails a run where a module answers more records than its edge declares, or none for an exactly one edge, naming the record, the edge and the module (`MOVENG_RUNTIME`); nothing checked a module's count before. Why: every module already declared a count for each edge and the host threw it away, so every walk was a set. `"From ${msg-[:Sender]->.Name}"` was refused, and a read off an empty edge checked clean and wrote nothing.
- **Breaking, from 0.17.0: a read over many is a list at run time, for none and for one record as well** (guide, section 6). A program that checks clean under both releases can run differently: `List.includes(walk.F, v)` over one record is now right, `map(walk.F, …)` runs over none and one record (it failed the run), a read over none written into a list field writes `[]` (it wrote nothing), `count(m-[:Lair]->.Counts)` counts the lairs, and an extraction's hop read and a field read off a block's returned records give `[x]` and `[]` where they gave `x` and nothing. A field of a record held in a field, read off a walk (`m-[:E]->.Extra.Owner`), runs, one value for each record; it failed the run before. Why: the checker typed a read over many as one value with a side flag saying "many", and each rule had to look for the flag; several did not. Other runs answer differently too, with no error from the checker (guide, section 6): a list field a module leaves out, or answers as null, reads as `[]` inside a held record and a list's members as well, and for records walked off a connection (`game-[:notes]->`), by the type the catalog lands them as; a listen's filter reads the same, so `count(x.Mark?.Items) == 0` now fires where it was skipped; a field the module said it could not read is never filled, so `[...x.Tags, "n"]` fails the run, also after a `refresh` unless the refresh answered it; a hop off a walked record is counted by the catalog's edge for the type it lands as, so a module that answers two records where its catalog says exactly one now fails the run at that hop; and a list written to a field the catalog declares a list is sent as a list when the module's `describe` leaves out `many` (it was joined into one text with ", "; no bundled field changes).
- **Breaking, from 0.17.0: a list where one value is taken is refused** (guide, section 7). A list written into a field that holds one value (`MOV_WRITE_FIELD_TYPE`), or compared with one value by `==` or `!=` (`MOV_COMPARE_TYPE_MISMATCH`), was accepted and compared or wrote its members one by one. `x.Categories == "Lead"` is written `List.includes(x.Categories, "Lead")`, inside a walk's brackets as outside; `--all` applies it, since a comparison with one value did not read the list's members. A list into a record field is refused too. Why: the old checks looked at a list's members, not at the list, so a wrong comparison checked clean.
- **Breaking, from 0.17.0: plain text is refused where an option with fixed choices, or a date, is taken** (guide, section 15). `Stage: t`, with `t` any text and `Stage` an option ("Seed", "Series A"), is `MOV_ENUM_PLAIN_TEXT`, and so is text among a list written into a list of options; a written text or number that is no choice is `MOV_ENUM_UNKNOWN_VALUE` wherever it is written, in a conditional (`flag ? "Seed" : "Bogus"`), a fallback or a list as alone. Text into a date field is `MOV_DATE_PLAIN_TEXT`, and its message names `Date.parse` for text that holds a date and `DateTime.toDate` for a date and time. A written choice, a conditional or fallback of written choices, an option read from a field whose choices are all among the target's, and a written date stay clean, as do comparisons (`c.Stage == t`). An option holding a choice the target lacks (`Stage: d.Phase`, where `Phase` may be "Exit") is `MOV_ENUM_UNKNOWN_VALUE`, naming the choice; a number, a boolean, a date or a date and time written into an option is `MOV_WRITE_FIELD_TYPE`, and a value read from an option that may hold more choices than it lists is `MOV_ENUM_PLAIN_TEXT`; 0.16 accepted these, as their base kinds fit. A choice is written inline or held by a name whose type says so: the checker does not follow a name, so `s = flag ? "Seed" : "Series A"` then `Stage: s` is refused. A variable now declares its type as a parameter does, or borrows a field's, naming the record (`s: <crm-[:Company]->.Stage> = flag ? "Seed" : "Series A"`), and a value that does not fit it is `MOV_BINDING_TYPE`; a closure written inside an expression declares its return as a function does (`map(xs, (x): <Thesis> => x.Hot ? "Hot" : "Warm")`). A typed variable, a typed parameter's argument and a `return` under a declared return type meet a value by the field's one fit: written choices fit, and a value fits an option when every value it can hold is among the choices, in any order. A written `null` is refused there too where the declared type cannot be absent (`s: <Stage> = null` is `MOV_BINDING_TYPE`, `f(null)` for a `<number>` parameter `MOV_CALL_ARG_TYPE`, a `return null` under a declared return `MOV_RETURN_TYPE`), as a value that may be absent already was, and a record type takes it no more than a value type does; `<json>` still takes `null`. Each refusal names both remedies: fill the value (`x ?? …`), or declare the type as one that may be absent. A declared type says so with `| null` as its last member, on a parameter, a return or a typed variable (`function findScore(name: <text>): <number | null>`, `was: <crm-[:Companies]-> | null> = company-[:@old]->`), as TypeScript's `number | null`; a list and a record type written out in full take no `| null`. A record that may be absent (`only(…)`, or a call that may answer none) is refused as an argument to a record parameter that cannot be absent (`MOV_CALL_ARG_TYPE`), written inline or held in a name, as it already was in a typed variable and a `return`; 0.16 took it written inline. A function or closure with no declared return that returns `null` on some path, or can reach its end without returning, answers a value that may be absent whatever the order of its returns, as `flag ? x : null` does, where 0.16 typed its call as present or left it untyped; one with a return the checker cannot type now answers an untyped value whatever the order of its returns, where 0.16 did so only when that return came first. A typed variable, an argument and a `return` now hold a value to a declared type by one fit, so a name bound to `null`, a value or a call that may hold a record, a record literal's key the type lacks and a value that may be absent under a declared node type are refused in all three where 0.16 refused them in only some, and a node fitting a declared node type and `flag ? null : null` under `<T | null>` now fit; `flag ? null : null` and a call whose every return is `null`, handed to a type that cannot be absent, are refused as a written `null` is, and a `null`, written or held in a name, handed to a module's function in a `WHERE` is `MOV_ABSENT_REQUIRED` where 0.16 warned (`MOV_CALL_ARG_TYPE`); plain text returned under a branded return type is `MOV_BRAND_REQUIRED`, as a variable and an argument said. Plain text there, written or the answer of a call, is said under `MOV_ENUM_PLAIN_TEXT` or `MOV_DATE_PLAIN_TEXT` where it was `MOV_BRAND_REQUIRED`, `MOV_CALL_ARG_TYPE` or `MOV_RETURN_TYPE`; a written text given or returned where a date is declared is refused, as in 0.16. A node field with no annotation written into an option is now refused at the node (`MOV_EXTRACT_NEEDS_ANNOTATION`), as one written into a date was, and one annotated `<text>` at its annotation (`MOV_EXTRACT_TYPE_CONFLICT`), naming the field's type to borrow. An option a module says may hold more choices takes text as before. `listen-fire upgrade` rewrites nothing, and the refusal holds the pin. Introduced by 0.17.0, a new compatibility key, since 0.16 accepted these lines. Why: an option's base kind is text, so the check asked only whether the value was text; TypeScript refuses a `string` where `"Seed" | "Series A"` is asked for, and the module refused the value at run time or stored a value that is no choice.
- **Behaviour changed, from 0.17.0 (also a fault in 0.16.x): a walk's LIMIT goes to the module only when the module applies the whole WHERE** (guide, section 6). A module that stopped at N records before the engine's own test of the rest of the WHERE answered fewer than N matches, or none: `-[m:Messages WHERE m.Subject != "x" ORDER BY m.Date LIMIT 5]->` over a module that filters `Subject` by `==` only. The LIMIT now goes only where the walk has no WHERE, or the WHERE is an `AND` of comparisons of one field by an operator the module declares for it, each against a value written in the program or held in a name (not a template, a `?:` or arithmetic). An `OR` withholds it: write `d.Stage IN ["Won", "Lost"]` for one of several values. Otherwise the engine reads what the edge answers, filters, orders and limits itself, and so it does over an edge whose module declares nothing about its filters. The bundled Dealroom, Evertrace, Gmail and Granola modules stop at the LIMIT only when they applied every test of the WHERE exactly; a module that matches a test more loosely (Gmail's `subject:` search also finds "Invoice 12" for ``m.Subject == "Invoice"``) returns all its matches, and the engine cuts. An answer can only gain records that were wrongly missing. Such a walk reads the whole edge, page by page, and does not stop at N, so a module outside this repository that pages and honours `limit` is called for more pages. Reading the whole edge costs: ``dealroom-[c:Companies WHERE NOT (c.`Growth Stage` == "seed") ORDER BY c.Name LIMIT 5]->`` was one request with a wrong answer in 0.16, and in 0.17 it reads every company, so the Dealroom module fails the run past 10,000 rows, naming the remedy. Write the WHERE in a form the module declares for the field: Dealroom declares `==` and `IN` for `Growth Stage`, so name the stages wanted with `IN`. A module author declares exactly the operators the module applies (guide, section 13).
- **Breaking, from 0.17.0: a list is never absent** (guide, section 8). A fallback after a list (`coalesce(xs, y)`, `xs ?? y`), a null test (`xs == null`, `xs != null`, `exists(xs)`) and a list as a condition (`if`, `?:`, `!`, `||`, `&&`, a `WHERE`) are refused (`MOV_LIST_NEVER_ABSENT`): the fallback is never taken, the test is never true, and the condition is true even for an empty list. Write `count(xs) == 0` or `count(xs) > 0`. `listen-fire upgrade` offers no fix, since the meaning differs. A list field a module leaves out, or answers as null, reads as `[]` unless the catalog marks it possibly absent. Why: a read over many gives `[]` for none now, where 0.16 gave absent, so these lines would change their answer without a word.
- **Breaking, from 0.17.0: a list is not written into text** (guide, section 9). `"${xs}"` and `Text.concat(…, xs)` over a list are refused (`MOV_TEXT_PART_LIST`) and written with `Text.join`; `listen-fire upgrade` applies that unasked for a list of text, and `--all` writes `only(…)?.F` for a walk read that holds one record. A walk read in no particular order cannot be joined (`MOV_FOLD_NEEDS_ORDER`, and see the next bullet). Why: the old text joined the members with commas and no space, hiding which list had been written.
- **Breaking, from 0.17.0: `first`, `List.last`, `xs[0]` and `reduce` over a walk that comes back in no order are refused** (guide, section 9). A walk over an edge that holds many, with no `ORDER BY` on that hop, has no first and no last: `MOV_FOLD_NEEDS_ORDER` says to order the hop, or to write `only(…)` where one record was meant. Over an edge that holds one or none the same call stays clean. A hop that holds many after a hop in no order leaves the walk in no order. `listen-fire upgrade` offers no fix. Why: the call answered whichever record the module happened to return first, which could differ from run to run.
- **Breaking, from 0.17.0: `...` of one value is refused** (guide, section 7). `[...tx]` with `tx` one text or one record, and a read over an edge that holds exactly one record, are `MOV_LIST_SPREAD_NOT_A_LIST`: write it as a member (`[a, tx]`) or spread a list. `listen-fire upgrade` offers no fix. Why: a spread splices a list's members in, and one value was spliced in as if it were a list of one without a word.
- **Breaking, from 0.17.0: `CONTAINS` is retired, and `value IN listField` inside a walk's brackets with it** (guide, section 7). Membership of a list is `List.includes(m.Labels, "urgent")` and a substring is `Text.includes(m.Subject, "invoice")`, inside a walk's brackets as outside; `d.Stage IN ["Won", "Lost"]` is unchanged. Every `IN` inside brackets is retired except a field of the record against a list that reads nothing off the record. Each old spelling is `MOV_V5_SPELLING`, and `listen-fire upgrade` rewrites it unasked inside brackets where the rewritten program means exactly the same; `--all` writes `CONTAINS` of a list outside brackets, a value that itself reads the record (`m.Tags CONTAINS m.Name`) and `IN` over text, which in 0.16 never matched. A bare name inside the brackets is a variable from outside the walk, a field is read through the hop's alias, and a bare field beside a retired `IN` draws one error. `IN` over a list the program holds (`d.Stage IN stages`) is sent to the module with the list written out. A list field filtered by membership over an unbounded source needs its module to declare `contains`, or the walk is refused (`MOV_HOP_FILTER_UNSUPPORTED`; a program over a module outside this repository can be newly refused), and the message offers `filter(…, (m) => List.includes(m.F, "a"))` after the walk as the other remedy, except on a walk with a LIMIT. For module authors: list membership reaches a module as op `contains` with the field on the left, whichever way a program spells it, so a module that filters a list field declares `contains` for it. Why: one spelling for one test, and a module takes a list filter the same way however it is spelled.
- **Breaking, from 0.17.0: a call after a dot is refused, a record that may be absent is guarded whatever bound it, and `null` into a required field is refused** (guide, section 10). `monster.Name.lower()` is `MOV_FUNCTION_UNKNOWN` wherever it stands, a write's field value included, and the message writes the call (`Text.lower(monster.Name)`). A name bound to `flag ? only(w) : null`, or a function's answer, must be tested or read with `?.` (`MOV_ABSENT_REQUIRED`). `Title: null` into a required field is `MOV_ABSENT_REQUIRED`, and so is `x?.F` through a record that may be absent where a value is needed (`c.Previous?.Name ?? "unknown"` is the form to write). Why: each checked clean and failed the run, or wrote nothing.
- **Breaking, from 0.17.0: a function a field offers is called by its plain name, as that field's value, and nowhere else** (guide, section 11). Slack's `SLACK_MESSAGE` anywhere but the message text is `MOV_FUNCTION_UNKNOWN`; it checked clean and failed the run before. A closure's body in that field's value is refused too. A catalog built before this release carries no offered functions, so a host must rebuild it (guide, section 14). Why: a function that runs only as one field's value should be refused where it cannot run.
- **Breaking, from 0.17.0: a field read off a list of texts or numbers is refused, and `exists(name)` over a name that holds a block's returned records is refused as any list is** (guide, sections 8 and 12). `titles = map(posts, (p) => p.Title)` then `titles.Title` (or `titles.Title == null`) checked clean and is now `MOV_TEXT_HAS_NO_FIELDS`: read `Title` off `posts`, or use `titles` itself. `exists(none)` over `none = gh-[n:Notifications]-> { return n.Title }` is `MOV_LIST_NEVER_ABSENT`: write `count(none) == 0`.
- **Breaking, from 0.17.0: a field read off a date, a date and time, a file, or a list of them is refused** (guide, section 16). `d.Year` with `d` a date checked clean, and the checker did not know what it was; the run read nothing there. It is now `MOV_TEXT_HAS_NO_FIELDS`, the code of a field read off text, as is the same read off a list of lists of text or numbers, or off text held in a record's or a map's member (`p.a.x`, `by.key?.x`). A field read across records and one off a JSON value stay clean. `listen-fire upgrade` rewrites nothing, and the refusal holds the pin. Introduced by 0.17.0, a new compatibility key, since 0.16 accepted these lines. Why: a value with no fields has nothing to read, as TypeScript refuses `d.foo` on a `Date`, and the read gave nothing without a word.
- **`fire` is a reserved word: no binding, parameter, alias, import or function is called `fire`** (guide, section 2). `fire = 1`, `function fire()`, a parameter `fire` and a hop's alias `-[fire:People]->` are refused (`MOV_V5_HIDES_BUILTIN`, as a core word is), and `fire` followed by anything but a function call is refused where it is written. Rename each by hand, the declaration and every read of it; the message suggests `fired`. `listen-fire upgrade` renames nothing, and the refusal holds the pin. A field, a record's key, an edge or a string called `fire` stays as it is. Introduced by 0.17.0, a new compatibility key, since 0.16 reads `fire` as a name wherever no call follows it. Why: `fire Name(arguments)` starts a new run, so a name called `fire` made one word a statement in one place and a value in another. A name called by another word that starts a statement (`listen`, `if`, `link`, `write`, …) is now refused in the same places, as a binding of one already was. `run` starts no statement and is a name like any other: `run = 5` binds, and a line that begins `run Foo` gets the error any unknown statement gets, where it had its own message.
- **An old spelling inside a listen, await or block head is read and refused like anywhere else**, from 0.17.0 (guide, section 12): the head's walk takes what the same walk takes in an ordinary slot, the same `MOV_V5_SPELLING` and fix, one for each old spelling (`listen to ch-[m:Messages WHERE LOWER(m.Note) == "x"]->` is refused, written `Text.lower`). Why: the checker never read a head's spellings, so a 0.16 program with an old spelling there checked clean, and a retired function there (`List.sum`) then failed the run. `listen-fire upgrade` rewrites them: the safe ones unasked, the rest with `--all`.
- **A field read off a value that has no record is typed from that value alone, never from a name in scope**, from 0.17.0 (guide, section 12). With `j` a JSON value, `x = 5` then `y = j.x` gave `y` the type of the binding `x`, a number; `y` is now what `j.x` gives when nothing is called `x`, a value the checker does not know. The same held for a closure's parameter (`(x: <{ n: number }>) => j.x` answered `{ n: number }`), for each step of `j.a.x`, for a read through a record's field or a dictionary's value (`d.a.x`, `by.key.x`), and for JSON, text, numbers, dates, lists and values the checker cannot type alike. A tightening in the 0.17 release: a program that leaned on the borrowed type now checks as it does with nothing called `x` bound, so a sort keyed on `j.x` is refused as a key it does not know, and an argument once refused for the binding's type is no longer refused. Why: a field read never depends on what else is in scope.
- **`members(<T>)` is the list of its type's options wherever it is bound to a name**, from 0.17.0 (guide, section 12). `theses = members(<Thesis>)` (and the same call written inside another, which the check binds to a name of its own) bound no type, so what was read off it was never checked; it is now the list of `Thesis`'s options, so counting, joining and mapping it check as they do over any list of text, and a line that leaned on it being unknown is refused:

  ```
  if (first(theses) == "Bogus") { … }   # refused: "Bogus" is none of Thesis's options; write one of them
  g(first(theses))                       # refused where g takes <text>: the list may be empty; write g(first(theses) ?? "none")
  ```

  A tightening in the 0.17 release. Why: `members(<T>)` is the one place a type's options become a value, and a value the checker could not type there let a typo or an empty list through without a word.
- **A date and time written with a space between the date and the time keeps its time**, from 0.17.0 (guide, section 12). `DateTime.parse`, `DateTime.toDate`, `DateTime.format`, `DateTime.toIso` and `Date.format` read `"2026-03-12 10:00:30+01:00"` (as Postgres writes a timestamp) as the `T` form is read; before, they read it as midnight of its date. A lower case `t` parts the two as well (`"2026-03-12t10:00:30z"`), and `Date.parse`, `Date.daysBetween` and `DateTime.at` read such a text's date. A text whose time does not read (two spaces, a two digit offset such as `+01`, words after the date) keeps its old answer. Why: the time was dropped without a word, while the folds, sorts and comparisons already read the same text with its time. A fix, and it changes the answers for such text from 0.17.0.

  ```
  DateTime.parse("2026-03-12 10:00:30+01:00")   # was "2026-03-12T00:00:00.000Z"
                                                # now "2026-03-12T09:00:30.000Z"
  ```
- **Breaking, from 0.17.0:** Node 24.20 or later is needed (guide, section 12). Every package's `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`), and a served module's default runtime is `node 24`. Why: the toolchain and its tests run on Node 24 only.
- **Breaking, from 0.17.0: the record before a write holds one record or none** (guide, section 17). `company-[:@old]->` is read as an edge a module declares to hold one record or none: the record as it stood, or none where the write created it. `was = company-[:@old]->` is the record or absent, `company-[:@old]->?.Stage` its field or absent, and `company-[:@old]->.Stage` is refused (`MOV_ABSENT_REQUIRED`); `first(…)`, `only(…)`, `count(…)` and `exists(…)` around it answer as before, and `map(…)` of it is refused (`MOV_COLLECTION_OP_NOT_A_COLLECTION`). A walk off a write's or a match's handle is counted by its edges, as a walk off any record is: `h-[:Site]->.Title` over an edge that holds exactly one is the title, as in 0.16 where the read found one record. A pick by position off one record (`was[0]`, also off an edge that holds one or none) is refused (`MOV_AT_RECORD_KEY`): the record before a write is no longer a list, so there is no position to pick. `listen-fire upgrade` rewrites none of these, but for `?.` on a read off a name that holds the record, as for any name that may be absent. Introduced by 0.17.0, a new compatibility key, since 0.16 read these as walks over many. Why: there is at most one record before a write, and 0.17 gives edges a count; read as a list, its field read was a list of one, and `first(…)` was needed to reach the one record.

- `fire Name(arguments)` starts a new run of a top level function on the text the project holds now, for the file that declares it. The firing run does not wait for it and carries on with its next statement. A call (`Name(arguments)`) stays inside the run and the text it was saved with. Why: a waiting run resumes on the text it started with, so a flow that waits weeks for a person ran old text after the wait. Written as a chain of functions, each waiting with `await` and then firing the next, every step after a wait runs on the newest text ([handbook](packages/handbook/chapters/asks.ts), `hand-off-to-a-new-run`).
- The target is a function declared with `function`, in the firing file or one it imports (then the new run starts in the file that declares it); a listen's own block cannot be fired. Arguments are values, records and files: a record is read live by the new run, and a closure cannot be an argument. The arguments are checked against the function's parameters on the current text when the fire happens. At a resume, a `fire`'s arguments are not checked against the run's own text: they are checked when the fire happens. A fire tried again after a crash starts one run. A fired run stands if the run that fired it fails later. A dry run fires nothing. An argument that is the event is refused (`MOVENG_FIRE_MISFIT`): a run started by a fire has no event.
- Four checker codes: `MOV_FIRE_NOT_FUNCTION`, `MOV_FIRE_NOT_TOP_LEVEL`, `MOV_FIRE_CLOSURE_ARG` and `MOV_FIRE_OUTSIDE_FUNCTION` (a `fire` outside a function, a walk at the top of a file included).
- Four engine failure codes, each failing the firing run: `MOVENG_FIRE_CAP` (the project already holds `fireLimit` fired runs open), `MOVENG_FIRE_MISSING` (the function is gone), `MOVENG_FIRE_MISFIT` (the arguments no longer fit its parameters) and `MOVENG_FIRE_UNSERVED` (the host does not serve fires).
- `fireLimit` in `lf.yaml`: the most fired runs a project may have open at once, `10000` by default. A fire at the cap fails. It guards against fires that multiply (each run firing several more), as a limit on processes guards against a fork bomb; a chain of one run firing the next never reaches it. It is not a quota.
- `listen-fire runs show <run>` prints `fired by run <id> at <address>` and a `fired run <id> (<function>)` line for each run it fired; `--json` has `firedBy: { run, at }` and `fired: [{ run, function }]`. `listen-fire cancel <run> --fired` cancels a run and every open run reachable from it. `listen-fire cancel --fired` shows a run whose fired runs cannot be listed once, with the error. `listen-fire runs rerun` works for a failed run that was fired. A run that fired runs is refused a rerun unless forced (`--force`), as a run that wrote is, and the refusal names the runs it fired (`firedRuns` in `--json`); a forced rerun is a new attempt, so its `fire` statements start new runs, and the runs the earlier attempt fired stand. `listen-fire serve` logs a fired run's line as `run <id> <file>:<function> (fired by <id>) <status>`.
- For hosts: a new optional host family, `runs`, with the method `fire` (request `{ file, function, imported, args, key }`; answer `{ run }` or `{ refused: "cap" | "missing" | "misfit", message }`). A host MUST start one run for each (the firing run, its attempt, `key`), however often the request is repeated, and answer that run each time. The fired run's first entry carries `triggerMark`, the arrival mark taken when the fire was made. A host that does not serve `runs` fails a fire with `MOVENG_FIRE_UNSERVED`. A run's input gains `args`, the arguments of a run a `fire` started ([host-families.md](docs/contracts/host-families.md)).
- The run trace gains the kind `fired` (the function, the run it started, and at `values` its arguments), so the trace version moves from 1 to 2: a version 1 reader refuses the new kind by name ([run-trace.md](docs/contracts/run-trace.md)).
- For store modules ([store-slot.md](docs/contracts/store-slot.md)): `runs.start` takes `firedBy`; new methods `runs.openFired` and `runs.firedBy`; a new work kind `fired_run`; `runs.lapsed` leaves out a fired run whose lease was never taken. `@lf/postgres-store` gains migration 19. `events.startRun` takes `firedBy` too. A store without them still works for runs that fire nothing: it keeps no `firedBy`, and every `fire` against it fails (`MOVENG_FIRE_CAP`, naming `runs.openFired`). Any other failure of the count fails the firing run with the store's own error. The module kit's store table serves the new methods and keeps `firedBy`.
- A waiting run is checked again when it resumes, and now only for what it can still do. Three rules: for a run parked by this release or later, a line the run has already passed is not held against it, so a system that stopped taking something the run wrote before it waited no longer refuses the resume; a plain value the run holds keeps the type it had when it waited; code still ahead of the run must check against the systems as they are then, and a broken line there refuses the resume (`MOVENG_CHECK`, naming the line). Before, any error anywhere in the saved text refused it. Code counts as passed only when it is certain: a loop body, a collection operation's closure, a `race` arm, and a function that code ahead still names are never passed.
- The saved state of a waiting run gains two optional members, so version 4 stays: `declared` beside each value the run holds (where it was declared, and for a plain value its type), and `heldTypes: 1` on the state when none was missed ([park-state.md](docs/contracts/park-state.md)). A state without them, a run parked by an earlier release included, keeps the whole text check on resume, as before. A run whose later code names a held value whose type could not be saved gets the whole text check too, and a refusal then says which value (`the whole text was checked, because the run holds <name> and its type could not be saved`).
- A resume that forgave errors in passed code logs one line, `the resume's check forgave N error(s) in code the run has passed`; `listen-fire` prints it to stderr.
- For hosts (guide, section 14): a parked run's record may carry `declaredType` and `unknown` ([park-state.md](docs/contracts/park-state.md)); the program tree carries `"spelled":"call"` on a membership written as a call; a host's own listen judge must fill a declared list field an arrival leaves out as `[]`, at every depth, as the engine's judge does, and leave a field named in `unknown` unfilled.
- For hosts: the TypeScript host no longer pre-checks a resume or a race settlement: the engine's check is the only one. A host that runs the engine with `nativeCheck` off gets no check on a resume from the engine and must do its own ([host-families.md](docs/contracts/host-families.md)).
- What changes at a resume, in both directions, for a run parked by this release or later. Why: the run really holds the value it read before the wait, so the check now judges the code ahead against what the run holds, where the whole text check judged it against a value the run would read today. A run parked by an earlier release is unaffected. A refused resume ends the run, so the first class matters.
  - Refused now that the whole text check let through: a plain value held across a wait is checked as the type it had when the run parked, so code after the wait that fits only the system's newer type refuses the resume. Example: a close date was text when the run parked, the adapter has since made it a date, and code after the wait compares the held value with the same field read again (`monster.CloseDate != due`): the two sides no longer have one type. The same holds for a declared node whose field borrows a system's field type (`stage: <crm-[:Company]->.`Stage`>`) when the held value is of the old type.
  - Passed now that the whole text check refused: code after the wait that uses only the held value, in a way the type it had allows, no longer refuses. Example: the value was a number when the run parked, the field has since become a date, and the code after the wait adds one to the held value (`due + 1`).
- `listen-fire check` compares the runs that are waiting with the project's files and warns for each fire they would fail at: `MOV_WAITING_FIRE`, one warning per function and mismatch, placed at the function's declaration (line 1 of its file when it is gone), naming the waiting runs (three ids in the text, all in `--json` as `runs`, with `fails`). A fire it could not compare is counted in one warning, `MOV_WAITING_UNCOMPARED`, as the number of waiting runs with such a fire. To do so `check` opens the project's store (`--store` and `--team` as the other commands take them) only to read. A SQLite state file is opened read only (it is never created, upgraded or cleaned, and an older `serve` on it is undisturbed), so a project that never ran is checked as before; a Postgres schema is only read, never migrated. For a store module, `check` starts the module and asks it to list its waiting runs, and what the module does then is the module's own. A state file written by 0.16.5 is compared as it is; one whose tables this release cannot read (too old to hold them, or changed by a later release) is not compared, and `check` says so with both remedies (an older file is brought up to date by any command that opens it, such as `listen-fire runs list`; for a newer one, use the release that wrote it). A saved state that does not read leaves that one run uncompared and the others are still compared. A store it cannot read gives one line on stderr, `waiting runs were not compared: <why>`, and a report that stops partway still prints what it had found. The warnings never change the exit code or the error count.
- For store modules: `parks.states` lists the parked states of waiting runs without claiming them; a module that lacks it is read as unable to list them ([store-slot.md](docs/contracts/store-slot.md)). For hosts: the engine entry `waiting_fires` takes the waiting runs' saved texts and states and the current catalog and answers the same findings ([host-families.md](docs/contracts/host-families.md)).
- `listen-fire add <module>[@<version>]` fetches a WebAssembly module from a container registry, found by its name in the modules list or by its registry address, into `lf-modules/` and pins its version and checksum in `lf.lock`. It prints what the module may reach before fetching, and on a terminal asks first. It refuses a module that needs an adapter protocol this listen-fire does not speak, before fetching it. Only WebAssembly modules can be added in this release; a remote module or an MCP server entry is refused by name ([the contract](docs/contracts/module-lock.md)). No `@lf/` module is published to the registry yet, and no module is listed yet.
- `listen-fire install` rebuilds `lf-modules/` from `lf.lock`, and removes a module folder `lf.lock` does not name. `--frozen` changes neither `lf.lock` nor `.gitignore`, and fails when `lf.lock` is not in the form listen-fire writes. `listen-fire update [<module>]` and `listen-fire remove <module>` keep the two in step; `update --dry-run` shows what would change and fetches no module file. `add`, `install` and `remove` refuse `--dry-run`.
- `listen-fire modules publish <module folder> --to <registry address> [--dry-run]` pushes a built WebAssembly module to a container registry, in the form `listen-fire add` reads. With its token, it checks that the version is not already in the registry. It refuses to publish a version that is already there. It needs a token that can write there, in `LF_REGISTRY_TOKEN_<HOST>`. It always needs `--to`: no name maps to an address, `@lf/` names included. Before it sends anything, it reads the module's `package.json` and starts the module once, with no network, to read the adapter protocol the module states. It refuses a folder that `add` could not install, and says why. `--dry-run` does all of that and sends nothing. A listen-fire built without the `registry` and `wasm` features refuses it.
- `listen-fire modules publish <module folder> --json` prints one object: the module's name and version, where it goes, the file's checksum and size, the hosts it may reach, the protocol it states, and `published`, which is `false` with `--dry-run`. When publish refuses the module, it prints the message as `error` and its code as `code`, such as `PUBLISH_VERSION_EXISTS` for a version the registry already has, and exits 1 ([docs/lf-json.md](docs/lf-json.md#listen-fire-modules-publish-module-folder---json)).
- A module's `package.json` gives the name programs connect it by in `lf.name` (`"lf": { "name": "@lf/airtable" }`). `modules publish` refuses a module whose manifest states an adapter type other than the name programs connect it by. That name is the part of `lf.name` after the last `/`, with any character that is not a letter, a digit or `_` written as `_`. So `@lf/airtable` needs the adapter type `airtable`.
- `listen-fire check` now verifies `lf-modules/` against `lf.lock` first, with no network, and stops on a module that is missing or altered. A project without `lf.lock` checks as before.
- A module in `lf-modules/` is found beside the externals folder. A settings file whose `component:` names it now runs the pinned copy instead of the bundled one. A module set up both ways under one name is refused by name.
- `listen-fire connect` of a module it cannot find now says how to fetch it with `listen-fire add`, then asks for a server URL as before.
- `add`, `install` and `update` list `lf-modules/` in the project's `.gitignore` when they write a module there.
- A listen-fire built without the `registry` feature refuses `add`, `install` and `update` and says why. `remove` and `check` work in it.
- A private registry's token is read from `LF_REGISTRY_TOKEN_<HOST>` (`LF_REGISTRY_TOKEN_GHCR_IO` for `ghcr.io`).
- A module is found by name through the modules list: one JSON file per module, holding the module's registry address, the hosts it may send requests to, and every released version with the checksum of its release. `listen-fire add @scope/name` reads that file, so `add @lf/airtable` and `add @acme/weather` are found the same way. Nothing maps `@lf/` names to an address. `LF_MODULES_LIST` sets the address of another copy of the list. `add` of a registry address reads no list, and its output says the module is not from the list ([the contract](docs/contracts/modules-list.md)).
- Every listed version has the checksum of its release: the SHA-256 of the registry's entry for that version, which holds the module's manifest and the checksum of its file. `add` and `update` of a module added by name offer only listed versions, and refuse a release whose checksum differs (`MODULE_CHECKSUM_NOT_LISTED`), so an author cannot replace a version they released or change its hosts. `add` of a name and `update` of a module added by name refuse a version that reaches a host its entry does not list (`MODULE_HOST_NOT_LISTED`). `add` refuses it with or without `--yes`.
- `listen-fire modules publish` prints the line to add to the module's entry in the list, `"<version>": "sha256:<checksum of the release>"`. `--json` holds the value as `digest`.
- A lock entry carries `listed: true` for a module added by name, and `update` reads the list only for those. `add <address>` of a module added by name is refused (`MODULE_ADDED_BY_NAME`): remove it first. `install`, `check` and `run` never read the list, so a project keeps running when the list is down or an entry is removed; only `add` of the name and `update` of the module stop, and they say why. `lockVersion` stays 1.
- Nothing under `lf-modules/` is read, written or deleted through a symbolic link, and `check` reports one.
- `listen-fire` never writes `lf.lock` or `.gitignore` through a link. A `.gitignore` that is a link, or cannot be read, is left as it is, and the command says so.
- `add` refuses a module whose name is already pinned from another source, and says to run `remove` first.
- Every command checks every entry of `lf.lock` when it reads the file, so `check` and `install` agree on what a valid lock is.
- `update` says so when the registry's newest version in a module's range is lower than the version pinned, and leaves the module as it is.
- `listen-fire` refuses an `lf.lock` with a field it does not know, because a newer listen-fire wrote it.
- `loadInstalledModules` (`@listen-fire/embed`) loads the modules `listen-fire install` wrote into `lf-modules/`. It checks each file against `lf.lock` and refuses one that differs, by the same names `listen-fire check` uses. Each module is named as programs connect it.
- `createEmbeddedHost` refuses two modules with one adapter type, naming both. It used to keep the last one.
- `listen-fire check`, `run` and `install` refuse a module whose lock entry needs an adapter protocol this listen-fire does not speak. `install` refuses it before fetching anything.
- Every `listen-fire` command that reads `lf.lock` refuses one that is a link.
- `listen-fire init` no longer writes its example program through a `movements` folder that is a link. It says so and writes the rest.
- `loadComponentBytes` (`@listen-fire/module-kit`) loads a WebAssembly component from bytes.
- A failed `check` or `run` for an adapter that nothing supplies now adds a hint to run `listen-fire add`.
- `add`, `install`, `update` and `remove` in one project wait for one another. They do so only when listen-fire can keep a lock file in its cache folder. When it cannot, the command still runs, and says on one line that other commands are not kept out. `add` asks its question before it takes its turn.
- `listen-fire credential add --public` prints the sign in address only once its callback can be answered.
- A module's list of hosts it may reach must be plain host names, and text from a registry is escaped before it is printed.
- Adapter protocol 2.11 records the two kinds of failed write: `listen-fire` says whether a failed write was applied (the Node engine reads either code as a failed write), and `listen-fire runs rerun` refuses a run whose write may have been applied. A module states no minor for it. `listen-fire` speaks 2.0–2.11.
- Bundled modules, each with its own changeset: Attio, Dealroom, Evertrace and Gmail push a membership test (`List.includes(c.Categories, "Lead")`) as the filter the old `==` sent, and Attio also pushes an OR of memberships and answers a reference value scheduled to end until then. Gmail's `To` and `Cc` are searched by the recipient's address, for membership only. Gmail gains the read only fields `From Address`, `To Addresses` and `Cc Addresses`, each holding the bare address in lower case, so a program tests by address with ``m.`From Address` == "rita@acme.com"`` or ``List.includes(m.`To Addresses`, "rita@acme.com")`` however the header wrote the name. In a walk both reach Gmail's search, and a listen filtered by one polls as any other listen does and fires only on a match. Airtable answers a list field made after it last read the table's fields as `[]`. Evertrace answers a removed signal or list as none, so the run fails by the edge's count. Stripe answers a signed delivery it cannot use with 200 and a logged reason, and 400 only for a body that is not JSON.
- Behaviour changed (patch): the bundled modules' shared retry helper no longer sends a write again after a server error or a lost connection. This holds for every write: creates, updates and deletes. Why: a write sent again after a server error could be applied twice. It resends a write only when the vendor answered "slow down" (429), when the connection was never made, or when a declared repeat header makes it safe. Otherwise the run fails, saying the write may have been applied. A passing 503 on a write used to be sent again; it now fails the run that way.
  - GitHub: the same resend decisions as before. The error's code and text change: it says whether the write may have been applied, and keeps GitHub's own answer.
  - Attio: a server error or a lost connection stops a write at once. Queries sent as POST are still sent again. A create or update that fails after one of its requests was applied says the write may have been applied.
  - Airtable: a server error or a lost connection stops a write at once. Its write errors name Airtable again.
  - Airtable: a write Airtable turned down (a 4xx such as 422) says it was not applied, and a write Airtable took but whose answer could not be read says it may have been applied. Run as a WebAssembly component, a write answered with a server error also says it may have been applied, and a rerun is refused unless forced; it used to fail with `not an object`, saying nothing about the record.
- An OAuth token endpoint's answer longer than 1 MiB fails the sign in or the refresh, and the error names the limit. A token answer is a few kilobytes; the limit only stops a runaway endpoint.
- Airtable runs as a WebAssembly component: `listen-fire` loads it in process, with no Node on the box and no process to start ([the contract](docs/contracts/adapter-protocol.md#a-module-as-a-webassembly-component)).
- An embedder's Node 24.20 or later loads the same file; it needs module-kit's two optional peers, and older Node is refused by name.
- `lf-external.yaml` names it with `component:`, which `listen-fire connect` now writes for Airtable. An older listen-fire refuses such a project; a project written with `module:` runs as before.
- Building `listen-fire` from source needs Rust 1.97; the light build has no WebAssembly and refuses a component by name.
- The language now parses URLs itself, in every build of the engine, so its answers no longer depend on the host's Node version. The answers are unchanged.
- A failed run says whether the write it failed on was applied: `writeFailed` in `listen-fire run --json` and `runs show --json` is `notApplied` or `mayHaveApplied`, from the module's new error codes ([adapter protocol](docs/contracts/adapter-protocol.md#errors)). `notApplied` comes from a "slow down" answer until the retries were spent, a connection never made, or a refused credential on a write. A write the vendor turned down as wrong (400, 409, 422) is `notApplied` for Airtable, which says so; it leaves `null` for a module that sends neither code, as the other bundled modules do.
- `listen-fire runs rerun` refuses a run that failed on a write that may have been applied, as it refuses one that committed writes: a rerun from the start may make that write again. `--force` reruns it anyway. In `--json`, `refused` is `writeMayHaveApplied`.
- `listen-fire modules test <module folder>` runs a module against its fake through a recording proxy: it checks every request and answer against the vendor's description, checks coverage, and breaks the vendor's answers one way at a time (slow down, server error, lost answer, fails every time, not signed in), judging the module by what reaches the vendor. It writes `kit-report.json` ([docs/lf-json.md](docs/lf-json.md#listen-fire-modules-test-module-folder---json)); how to prepare a module for it is in [the adapter protocol](docs/contracts/adapter-protocol.md#testing-a-module-listen-fire-modules-test). The light build refuses it by name.
- `listen-fire modules test <module folder> --live` reads once from your real account, through a proxy that refuses every write (except a request the module declares only reads, `lf.kit.onlyReads`), and writes `kit-shapes.json` beside the module: the shape of each answer (field names and types), keeping a field name only when the module's own fake answers a field of that name in the same place. The module's own sign in goes straight to the vendor, not through the proxy. Later runs hold the fake to those shapes, on top of the vendor's description when the module declares one. The run says, as a count only, how many fields your account answered that the fake does not. Read the file before you commit it: it holds only the field names and path words your fake already uses, with their types.
- A run's error for a refused credential names the credential (or the signer) and the module: `credential "x" was refused — module "m" says: …`. The text changed; the error code did not.
- `listen-fire modules test` judges a write sent twice by the module call that sent it. Each call of a program's run is labelled, and so is every request the module sends its vendor during it, in the header `x-listen-fire-kit-call`; the kit takes the header off before anything else sees it. A write program may now make several writes: a module that always sends one of them twice fails by name (`POST /v1/things was sent 2 times by one createRecord call`). Only the kit asks for the label (`LF_KIT_CALL_LABELS=1`), never with `--live`; a request without one is judged by the count over the whole program, as before ([the contract](docs/contracts/adapter-protocol.md#which-call-sent-a-request)).
- You can test a module you wrote by giving its folder: `listen-fire modules test ./weather`. The folder can be anywhere, and the module can have any name, such as `@acme/weather`. `modules test` takes the name from `lf.name` in the folder's `package.json`, as `modules publish` does. When the package names a built WebAssembly file, that file is what runs, so you test the file you are about to publish. When publish cannot read the folder's `package.json` or its module file, `modules test` refuses the folder in the same words, and exits 2.
- You can read a module you are writing with `listen-fire modules show ./weather`, from any folder, with no project. The module can have any name, such as `@acme/weather`. An argument that starts with `@` is a module's name and needs a project. An argument with a path separator in it, or `.`, `..` or an absolute path, is a folder, and never looks for a project, so an `lf.yaml` above that does not load does not stop it. A bare word such as `airtable` is the module of that name when the project here has one, and a folder of that name in the current folder when it does not. `--json` gives what it gives for a module named in a project, `protocolMinor` included, and adds `folder`, the folder it read. A built WebAssembly file is asked what it states with no network, as `modules publish` asks it. A module that runs from its source is started with Node on this machine, in a project of the kit's own, as `modules test` starts it. A folder that has no `package.json`, is not built, or holds a module file outside itself is refused in the words `modules test` uses, without the kit's prefix. For a folder the text has no `set up:` line, which would fail where no project holds the module; it says how the module gets into a project.
- `listen-fire completion` completes `modules show`, `modules test` and `modules publish`, and the flags `--json`, `--live`, `--vendor-url`, `--connect-with` and `--to`.
- Every published package now asks for zod 4.6.7, where most of them asked for 4.1.12. This repository already ran and tested on 4.6.7, but only through a setting that does not travel with a published package, so installing from npm gave you the older zod, and the type files the packages ship (built against 4.6.7) did not type-check against it unless you told TypeScript to skip checking the packages' own type files. Install the new releases and both match.

## [0.16.5] - 2026-12-05

A patch of the 0.16 key: it only adds, and refuses at check only writes that could not have run. **Which pins it reads:** `0.16.x`. It drops no pins.

- An update in place of a type its module changes but never creates (`write t { … }` on a `Theme` the module lists and listens to, but cannot make) is held to the type's fields: a wrong enum option (`MOV_ENUM_UNKNOWN_VALUE`), a field the type lacks (`MOV_WRITE_UNKNOWN_FIELD`) and a value its field's type refuses (`MOV_WRITE_FIELD_TYPE`) are refused at check, where they checked clean and failed at run time. So is an update of a type created only along an edge (its shape in `createShapes`), which was unchecked the same way. The type's fields reach the catalog in a new `updateShapes` ([catalog-snapshot.md](docs/contracts/catalog-snapshot.md)); creating the type is still refused (`MOV_WRITE_READ_ONLY_EDGE`). The catalog snapshot stays version 3. A program this refuses could not have run that write.
- A number or boolean literal written into an enum field is held to the enum's options by its text form, as a string literal is: `Accent: 5` is `MOV_ENUM_UNKNOWN_VALUE`, and `Rating: 3` into an enum of `"1"`, `"2"`, `"3"` checks clean. A non-literal number (a variable) is still not refused.
- `listen-fire catalog` and `listen-fire modules show` mark an edge `u` when a record it lands on can be changed in place: its module updates in place and the type has fields a write gives. A type its module changes but never creates read as read only (`-[:Theme]-> Theme`); it is `-[:Theme]-> Theme [r u]`. Marks run `r w u fires`, and `w` still means a write along the edge creates. The legend reads `plain edges read; [r w u fires] read, create, change in place, listen; ! required, * identifying, ~ read only`. The describing query's edges gain `update` and `spelledName`.

- A listen can declare the function it fires, as a block after its name: `listen to events-[s:Scrolls]-> fire Name { … }`. `Name` is an ordinary function name, held to the rules a `function` is: one name in any letter case, never a built-in's. The last hop's binder (`s`) is what lands, typed by the path, or by the landing type when the listen states one (`hooks-[p:Requests]-><Payment> fire Paid { … }`). Earlier hops' binders are the path's own (its WHERE reads them), not the block's: a listen hands its handler only what lands, as `fire f` does. A run, its trace and `listen-fire run Name` name the block's function as they name any function; `listen as "…"` still only labels the listen. Calling the block's function, or firing it from another listen, is `MOV_LISTEN_HANDLER_CALLED`: declare it with `function` to reuse it. `listen to x-[…]-> fire f` is unchanged.
- `a ?? b` is `coalesce(a, b)`: typed, evaluated and short-circuited as it is, and `a ?? b ?? c` chains. As in TypeScript, `??` binds looser than `||` and `&&` and mixing them unparenthesised is refused (`a || b ?? c`): group one side.
## [0.16.4] - 2026-12-03

A patch of the 0.16 key: it only adds. **Which pins it reads:** `0.16.x`; every program checks and runs the same, and a host that sets no recording option, `none` or `places` reads exactly the trace it read before. It drops no pins.

- A recorded write into a graph the run built names that graph: from `places` on, the `write` entry carries `into`, the binding its path starts from and the edges it walks (`{ name: "bag", path: ["entries"] }` for `write bag-[:entries]-> { … }`; a landing written in place, `write h { … }`, is `h` with an empty path) ([run-trace.md](docs/contracts/run-trace.md)). Nothing said which graph such a write went into, so a debugger showed a graph the run filled as empty. It is absent for a write to a connected system, a failed write, and a path that starts from an expression. `listen-fire runs show` prints it (`write not_landed into bag/entries`).
- A recorded collection function binds its parameters: at `values`, each parameter of the function `map`, `filter`, `reduce`, `List.groupBy`, `List.keyBy` or `sort` calls per member (`e` in `map(xs, (e) => { … })`) is an `assign` at each member's address (`s1.c0.i0`), before that member's statements, with its value. A walk's names were recorded and a collection function's parameters were not. The caps apply as to a walk's names.
- A recorded collection built-in counts its members, as a walk counts its landings: from `places` on, `map`, `filter`, `reduce`, `List.groupBy`, `List.keyBy` and `sort` each trace a `block` with the built-in's name as `root`, how many members it ran as `positions`, and how many the trace follows as `recorded` (at most 20 by default), at the op's own address (`s1.c0`) ([run-trace.md](docs/contracts/run-trace.md)). A `map` over 48 members traced its first 20 and nothing said 28 more ran, so a graph rebuilt from the traced writes looked complete at 20. `listen-fire runs show` prints it as a walk's: `block map: 48 landings (20 recorded)`. It asks for no `trace.append` of its own, and is absent with no recording option and at `none`.
- The trace stays version 1: `into` is one optional member, and the collection `block` adds no kind or member. A host that sets no recording option, or `none`, reads the trace it read before; a `places` trace gains only `into` and the collection `block`.

## [0.16.3] - 2026-12-02

A patch of the 0.16 key: it only adds. **Which pins it reads:** `0.16.x`; every program checks and runs the same, and a host that sets no recording option, `none` or `places` reads exactly the trace it read before.

- A recorded run names the function its listen fired, with what it was handed: at `values`, the trace opens with a `call` whose frame is `""` (the run's own body), carrying its argument ([run-trace.md](docs/contracts/run-trace.md)). Nothing entered a fired function on the trace, so a debugger's scope had no parameter.
- A recorded block binds its names: at `values`, each name its head binds (`n` in `monster-[n:Lair]-> { … }`) is an `assign` at each iteration's address (`s0.i1`), before that iteration's statements, with the record. Only assignments were recorded, so a block's alias had no value on the trace.
- At `values`, a record with no whole plain form is recorded as its own fields, its edges left out, where it was `unrecorded` ("not plain data"). That is every record of a connected system (the event, a walk's landings, as a gate read them or a block landed on them). Its fields are those its type declares readable, taken from the data its system answered with it: a key the program cannot read (an id, a token) is never recorded, and a record whose type declares no fields stays `unrecorded`. It is also a record that reaches itself, or whose field and edge share a name. The caps apply as before.
- The trace stays version 1: no kind or member is added. A reader that counts `call` entries meets one more, with no `return`.

## [0.16.2] - 2026-12-01

A patch of the 0.16 key: it only adds. **Which pins it reads:** `0.16.x`, as 0.16.0 and 0.16.1 did; every program that checked and ran under 0.16.1 checks and runs the same, and a host that sets no recording option reads exactly the trace it read before.

- A host can ask the run's trace to record each step: `recording` on the run's input ([run-trace.md](docs/contracts/run-trace.md); `SegmentInput.recording` and `RunInput::recording` in Rust). Absent, the trace is exactly today's. `none` keeps today's kinds without their data members; `places` adds each step's file, line and address and the new kinds; `values` adds what each step set or saw, capped (2,000 characters per text, 20 items per list, 20 iterations per fan-out, 256 KB of values per run, each overridable), and keeps today's members. `none` and `places` strip today's data members: `ai.prompt`, `field_miss.available`, an extraction's entities, files, replies and retries, a read's file name, type and detail, a plugin's url, fields and outcome, and every warning's message but the cost cap's.
- The trace's places and addresses: each recorded entry names its statement's lexical address and where it is written, its file named by the SHA-256 of its text. New entries: `recording` (a segment's opening, naming its files), `statement`, `assign`, `call`, `return`, `write`, `failure`, `parked` and `values_left_out`.
- From `places` on, a park is traced as `parked`, placed at the statement that waits, where a host with no option (and `none`) still reads the `gate` with outcome `false` it always did. `listen-fire runs show` prints it as a wait, not as `if: false`.
- From `places` on, a `write` entry carries `writeIndex`, its stored record's position in the segment's `writes` (the number provenance cites), so a host can join a step to the write it made. A failed write has none; a resumed segment's list starts again at 0. Without a recording option the entry is as it was.
- From `places` on, a `literal` origin in a write's field provenance carries `file`, the `sha256:` name a place's file has, so a value set in an imported library is told from the root file's lines. Without a recording option the origin is as it was.
- At `values`, a `gate` names what its condition read (`reads`), a `plugin` its `args` and `result`, and a traversal's `block` its landings (`landed`, with `recorded` from `places` on).
- `listen-fire run --record <none|places|values>` (nothing recorded when absent, so the stored trace is as it was; a run's resumes and reruns record alike), and `listen-fire runs show` prints each recorded step at its file and line, with its values when it has them.
- Existing entries keep their members and meaning; no pin changes and no checker diagnostic.

## [0.16.1] - 2026-11-21

A patch of the 0.16 key, from embedding the engine in a game. **Which pins it reads:** `0.16.x`, as 0.16.0 did; every program that checked and ran under 0.16.0 checks and runs the same. It accepts more programs (narrowing), makes runs that always failed work (a listen firing an imported function), and stops a listen judge firing for records its filter refuses. A movement that relies on the new narrowing is refused by a 0.16.0 host's check. **Rust API:** a struct built by its fields gains one: `PlanArrival` (`scoped`), `ParseRefusal` (`loc`), `answer::Answer` (`walks`) and `RecordPosition` (`held`); `PresenceProof::Field` carries `path` where it carried `property`.

- The embedding docs and the engine's doc comments say what a check answers: a clean or warning-only check answers with its diagnostics, and a check with an error throws `MOVENG_CHECK`, its error diagnostics (each with its span) in the error's `details`. They said the check answered "every diagnostic" as data. No behaviour changes.
- The handbook's guard checks the narrowing it teaches: a test through `?.` proving the field (`held?.Score != null`, then `held.Score > 3`), `exists(c.Previous) && c.Previous.Stage`, a field of a held record tested in the same condition, and a call to the right of a test. Its captured catalog gains a small reduced `airtable` entry, whose change type holds `Previous` and `Current` as records, so a probe can read a record held in a field. The handbook's text says a test proves the whole path and the call to its right is checked under it.
- The adapter protocol says what a module's value lists do: `enumValues` is closed (an unlisted value is an error, `MOV_ENUM_UNKNOWN_VALUE`; `cardinality: "many"` for a list of tags) and `knownValues` is open (an unlisted value warns, `MOV_VALUE_UNLISTED`; `knownValuePattern` exempts ids). A set the module owns should be closed, since a misspelt tag in a listen on an open list only warns. Documentation only.
- The adapter protocol and the catalog's field type say what `required` and `mayBeAbsent` mean: `required` is for writes (a write must give the field), `mayBeAbsent` is for reads (a read may find it missing, so it is typed as possibly absent). A field a read may find missing needs `mayBeAbsent`, whatever `required` says. Documentation only.
- The built-ins reference no longer says `Text.includes` and `CONTAINS` ignore case: they never did. Letter case counts, as in JavaScript's `includes`; `Text.includes(Text.lower(t), "urgent")` ignores it. The engine has a test for the mixed case. No run changes.
- The check answer lists each walk a function makes from a connection (`walks`, read by `functionWalksOf(answer)` from the engine package's `public/movement-engine`): the function, the connection and its module, where the walk is written, whether it is a wait, and each hop as a listen plan writes one (its edge, the record types it leaves and lands on, its alias and its WHERE whole). A walk is the checker's own, so one inside `exists(…)`, a call's argument (`only(dungeon-[b:Things WHERE …]->)`), a hop's WHERE or a closure is listed, and text in a string that reads like a walk never is: a host no longer scans the source to find which lookups its modules will be asked. With `isPurePredicate`, it tells whether the engine hands a hop's WHERE to the module. A library's functions are listed when the library is checked, not by a file that imports it; a listen's own walk is in its plan. No program's meaning or check result changes. In the checker crate's Rust API, `answer::Answer` gains `walks` (`walk_list::FunctionWalk`).
- `@listen-fire/movement-lang` exports `isPurePredicate`, and the `Expression` type it reads, from its main entry, where they were only under `expression/filter` and `expression/types`: a host tells by it whether the engine hands a hop's WHERE to the module (only one that calls no function and walks no edge), so it can refuse at install a lookup its module cannot answer.
- The engine package's log lines go to stderr by default, where they went to stdout and mixed into the output of the program embedding it; `routeEngineLogsTo` takes them as before. The line each run logs (`movement engine: engine=rust run=… outcome=…`) is at debug, where it was at info, so outside development it is not logged at all: a host that read it from its routed lines no longer gets it.
- A source that does not parse is refused at its line and column, as data, where only its message said where: the artifact's refusal is `{ error: { message, loc: { line, col } } }`, `RustCheckRefused` has `loc` (absent for a catalog snapshot that does not load), the engine's `MOVENG_PARSE` (from `parsePinned` and `checkPinnedInRust`) carries `{ loc }` as its details, and the Rust embed's `embed::check` gives its `MOV_PARSE` problem the line and column, where it gave `0:0`. It is still a refusal, with the same message. In the checker crate's Rust API, `ParseRefusal` gains `loc`.
- A test proves a path, as TypeScript narrows `a.b.c`: past a record held in a field (`c.Previous.Stage != null && f(c.Previous.Stage)`, `m.Row?.Score != null`, any number of records deep), and through a name a held record is bound to (`a = c.Previous`, then `a != null && a.X != null && a.X.Y`, or `a?.X != null`). A test proved one field off one name only, so each of these was refused (`MOV_ABSENT_REQUIRED`). A refusal of a read two records deep now names the whole path (`'m.Row.Owner' may be absent`), where it said `'Owner'` and suggested a test that did not parse. A field read off `a.X` with no test of `a.X`, and a call's result, stay refused, as in TypeScript. No program's meaning changes. In the checker crate's Rust API, `PresenceProof::Field` carries `path` (the fields read off `root`, in order) where it carried `property`, and `RecordPosition` gains `held`.
- A call written to the right of a test is checked under what the test proved, as the engine reaches it only when the test held: `a != null && f(a.Name)`, `exists(c.Previous) && f(c.Previous.Stage)`, `a == null || f(a.Name)` and `a != null ? f(a.Name) : ""` check clean. So does an index read tested and read in one `if` condition (`if (l[0] != null && l[0].Name == "x")`). The checker typed such a call (a function the program declares, `extract`, a collection operation) or index read before the test, and refused it (`MOV_ABSENT_REQUIRED`, `MOV_CALL_ARG_TYPE`); a nested `if` was the workaround. A call's result is still never narrowed, as in TypeScript. No program's meaning changes.
- That covers a plugin's call too: `exists(who) && game.stacksOf(who.Id, "def:a").Stacks > 0` and `who != null ? game.stacksOf(who.Id, …) : false` check clean, where 0.16.0 refused them (`MOV_ABSENT_REQUIRED`) though its refusal of the unguarded read suggested exactly the `&&` form. The engine asks a plugin only when the test lets it reach the call (`&&`, `||`, a conditional and an `if`'s condition short-circuit), and a test now pins that. The refusal's suggestions are tested taken as written inside a declared function's call, a built-in's and a plugin's; `who?.Id` passed to a declared function's `<text>` parameter is still refused (`MOV_CALL_ARG_TYPE`), naming its remedy. No program's meaning changes.
- A test through optional chaining proves the field it reads, as well as the record: after `if (t?.Hp != null)`, `t.Hp > 0` checks clean, as do `t?.Hp != null && t.Hp > 0` and `exists(t?.Hp)`. The checker proved only `t` and refused the comparison (`MOV_ABSENT_REQUIRED`), though the handbook said the field was proved. No program's meaning changes: the checker accepts more programs, and a test the proof makes redundant gets the Info `MOV_PRESENCE_TEST_CONSTANT`.
- A listen can fire a function the listening file imports: `import { frog } from "lib/frog"` with `listen to manual-[:Invocations]-> fire frog` checked clean, yet every run failed `MOVENG_NOT_FOUND: no movement named 'frog' in this program`. The engine now runs the function the import binds, in its library's scope, as a call to it runs; an aliased import (`import { frog as f }`, `fire f`) runs by the name the listening file gives it. The waits a delivery opens off the function's parameter are read from its library, in `listen-fire` and in `triggerAwaitsOf` (handed the check's `link`, a new optional input). The check's refusal of a `fire` that names no function now says it names "a function this file declares or imports". No program's meaning changes: these runs always failed.
- The listen judge answers undecided, where it answered fires, for a listen whose earlier hop is filtered by a WHERE the arrival does not carry the record for (a `resolved` hop the plan's `carries` does not name), unless the host says it kept the arrival to the records that hop lists (`scoped: true` on the judge's arrival, `delivery.scoped` on `listenFires`, `PlanArrival::scoped` in Rust). A host that did not scope such an arrival fired the listen under every member: a hit by a cursed sword and one by its uncursed twin both fired `listen to world-[t:Things WHERE t.Tag == "cursed"]->-[:HitsDealt]-> fire struck`. No program's meaning changes: the filter always said only the cursed sword. `listen-fire` scopes arrivals itself, and runs exactly what it ran; the embed kit refuses such a listen at save, as before. A Rust embedder building a `PlanArrival` by its fields adds `scoped`.

## [0.16.0] - 2026-11-13

A new compatibility key. A type can carry brands, a listen's filter and a wait's `WHERE` can call a pure function (a built-in, or a plugin member that declares itself pure) and the judge asks the host for its answer, and who acted is a claim a module publishes where `Actor`, `@user_*` and `@actor_*` stood. **Which pins it reads:** `0.16.x` only; a project or automation pinned to `0.15.x` is refused by name ("validate it under 0.16.0 and upgrade it"). **To upgrade:** run `listen-fire upgrade`; it reports each break below as a refusal or a warning for the author to answer, and moves the pin once every file checks clean (`--all` accepts the warnings). See `docs/language/migrating-to-0.16.md`.

- A type can carry brands, as TypeScript's intersection narrows one: `text & Brand<"claim:email/address">`, several as `text & Brand<"a"> & Brand<"b">`. A module's field or a plugin's argument or answer declares one in the catalog (`{ kind: "branded", of, brands }`; the catalog snapshot stays version 3), and a program's parameter type may ask for one. A branded value fits wherever its base type is asked for, and one with several brands fits where any of them is. Plain text where a brand is asked for is an error, `MOV_BRAND_REQUIRED`. Any operation on a value (a function, an operator, a conditional) drops its brand; binding it to a name or passing it on keeps it. A brand's name is compared whole, never parsed.
- A listen's filter and a wait's `WHERE` may call a pure function: a built-in that reads no clock, model or source (`` Text.regexExtract(m.`Verified From`, "@([^@]+)$", 1) == "acme.com" ``), or a plugin package's member that declares itself pure (`` m.`User Email` != null AND team.isMember(m.`User Email`) ``). Its arguments are read as the filter is (the hop's fields, literals, other pure calls), a brand is required where the plugin asks for one, and a value that may be missing is narrowed first (`MOV_ABSENT_REQUIRED`). Any other call there is refused, by name and why (`MOV_LISTEN_IMPURE_WHERE`, `MOV_AWAIT_IMPURE_WHERE`). Elsewhere a call in a walk's `WHERE` is bound first, as before (`MOV_CALL_NESTED`), a package's member included, which was refused there as an unknown name. A listen's plan names each plugin by its catalog key, says on the hop that it asks the host (`asksHost`), and lists each AND's and OR's terms that ask no host first. Inside walk brackets every namespaced built-in is written as outside them (`Text.regexExtract`, `Text.split`), where 0.15 read only the walk words. `x.f(…)` off a root that is not an imported package or a standard namespace is refused under 0.16 (`MOV_FUNCTION_UNKNOWN`): it now reads as one dotted call, where it once read as the built-in `f` scoped to `x`. `fail(…)` in a listen's filter or a wait's `WHERE` is refused as impure, since a filter answers yes or no and cannot fail.
- The listen judge evaluates a built-in a filter calls, as a run does, and asks the host for a pure plugin's answer. A verdict may now be `{asks: [{plugin, args}]}`: the first host function the judge reached for the arrival, asked only once every term before it in its AND held, a hop's local terms (the taken part too, when its module did not apply it) read first, so a local term that fails asks nothing. The host asks the plugin and judges again with the answers (`answers`: each question with its `value`, or `unreachable` and why). One the host could not answer leaves the arrival undecided, naming the plugin (`{undecided, unreachable}`). `judge_arrival` takes `answers`; `explain_arrival` (`explainArrival`) also names the first term of the filter that skipped the arrival. The engine's `listenFires` takes the answers as a fifth argument and returns `{asks}` only for a listen that calls a host function; `judgeArrival` takes `{nowMs, answers}`. A listen plan's filter may call a built-in by its canonical name and a plugin by its catalog key, which `engine-contracts`' plan schema now reads. A wait's `WHERE` calls a pure plugin through the run's own plugin call, once per arrival it judges. `listen-fire` and the embed kit answer no host function yet: an arrival that asks one is kept unjudged.

- `listen-fire` answers a listen's host functions (adapter protocol 2.10). It asks the module serving a pure plugin once per new argument, judges the arrival again with the answer until the judge needs no more (at most once per host call the filter holds, plus one), and keeps each answer by plugin and arguments until the module says it changed (`plugins.invalidate`, at `/api/public/adapter/<module>/plugins`) or the plugin's `maxAgeSeconds` passes; an answer it could not get is never kept. A module it cannot reach (it does not start, the connection fails, an HTTP error between) leaves the arrival waiting (`Arrival Not Judged`, kept `waiting`), and every later arrival of that listen that would fire waits behind it (`waiting behind an earlier arrival`); each listen that waits has a work row of its own (`judge_waiting`, so `listen-fire serve` runs it, as does a `listen-fire drain` behind `serve --doors-only`) that judges what it waits on again every 30 seconds (`LF_UNJUDGED_RETRY_MS`), oldest first, until the module answers, and a run each fires runs once. Arrivals found unjudged in one instant are read back in the order they came, not by their ids as text. An arrival whose delivery its module cannot be reached to read again keeps waiting; one its module refuses to read again is let go, reported once more with the module's reason, and the arrivals behind it are judged. An error the module answers itself leaves that arrival unjudged and holds nothing behind it. A wait's `WHERE` asks through the same kept answers (host families' `llm.transforms.answer`): a module out of reach leaves its arrival unjudged, the run parked, and the wait is woken to judge again on the same cadence; an error the module answers fails the run. The store slot's facts carry `waiting` (`unjudged.note`, `unjudged.list`), cleared by a new `unjudged.judged` (`@lf/postgres-store` migration 18; the SQLite state file adds the column). A replay (`listen-fire listens replay`) judges an arrival as it stands, never behind another. Protocol minor 10; `listen-fire` speaks 2.0–2.10.

- A pure plugin may answer a record of typed fields, or none, and a listen's filter or a wait's `WHERE` reads a field off its answer: `` m.`User Email` != null AND team.userFor(m.`User Email`)?.Level == "admin" ``. A plugin declares it as a `record` output that may be none (the catalog's `{ kind: "record", fields, maybeAbsent: true }`; a TypeScript declaration writes `output: { kind: "record", fields, optional: true }`; the catalog snapshot stays version 3). Its field is read with `?.`; `.` is refused where the answer may be none (`MOV_ABSENT_REQUIRED`), and a field it does not have is refused (`MOV_UNKNOWN_PROPERTY`). The read is a new expression kind, `field` (`{ type: "field", expression, field, optional? }`), which a plan's filter, the judge and a run evaluate: absent when the answer is none, compared as any absent value is. A host answers no record with no `data` (or an empty one) and no text. Bound to a name (`u = team.userFor(e)`), the answer is a value that may be absent: `u?.Level`, or tested first.
- Modules publish who acted as claims (a branded field; `docs/contracts/claims.md`): Slack `` `User Email` ``, `` `Pressed By Email` `` and `` `Sent By This App` ``; Telegram `` `Sender Email` ``; WhatsApp `` `Sender Phone` ``; Granola `` `Note Owner Email` ``; Attio `` `Changed By` ``. A field that can be null (a bot, a member with no address, an API token, a malformed number) is declared so, `text & Brand<"claim:email/address"> | null`, and a filter tests it for null before a host function takes it; Granola's owner address is never null. Email publishes none. The handbook teaches host functions in a filter, and `docs/language/migrating-to-0.16.md` is the guide from 0.15.
- **Breaking, from 0.16.0: a new compatibility key.** 0.16.0 reads `0.16.x` pins only and refuses `0.15.x` and older by name. Every change below is a break that ships under this key. To move a project up, run `listen-fire upgrade`: it checks every file as a move up from its pin, reports each break below as a refusal or a warning for the author to answer, and moves the pin once every file checks clean (`--all` accepts the warnings). The guide is `docs/language/migrating-to-0.16.md`.
- **Breaking, from 0.16.0: who acted is a claim, not `Actor`, `@user_*` or `@actor_*`.** A module publishes who acted as a branded field on what lands (Slack's `` `User Email` ``), and a filter passes it to a host function (`` m.`User Email` != null AND team.isMember(m.`User Email`) ``). Why: a claim says which module vouches for the value and what it is (an address, a phone), so a host can match it to its people, where the old fields mixed a vouched sender with whatever the payload said. Each retirement has a diagnostic under 0.16, none with a rewrite:
  - `listen-fire` no longer offers `Actor` on what lands (nor on a manual run's invocation). A read of `Actor` off a record that declares no such field is refused (`MOV_ACTOR_RETIRED`), naming the claims that record carries. A module's own field called `Actor` reads as before.
  - `@user_email`, `@user_name`, `@user_id`, `@actor_email`, `@actor_name` and `@actor_id` are refused (`MOV_ACTING_USER_RETIRED`), naming claims and host functions as what replaces them.
  - Host families version 3: `lookup.resolveActingUser` is gone, and with it the `lookup` family; this release serves version 3 only.
  - Adapter protocol 2.10: hosts no longer call `getActorCandidates` or `extractActor`, an actor identity has no `proven`, and an arrival's `actor` (2.7) is ignored (the embedding API's `Actor` and `Arrival::by`, module-kit's `firedActor` and email's arrivals' `actor` go with it). `engine-contracts` drops `normalisedActor`, `ACTOR_FIELDS`, `ActorCandidate`, `ActingUser` and `ActingPrincipal`; `docs/contracts/actor-field.md` is gone. A module that still offers the methods is never asked them.
- **Breaking, from 0.16.0: a Slack listen is open on upgrade.** Before 0.16 a host may have let only registered team members set a Slack listen off, and dropped the app's own messages; under 0.16 only the listen's filter decides. An upgrade from an older key tells each Slack listen whose filter calls no pure function taking a claim (`MOV_LISTEN_NOW_OPEN`, a warning with nothing to rewrite that holds the pin until `listen-fire upgrade --all`), naming the claims the event carries and `` NOT m.`Sent By This App` ``. A file written under 0.16 is told nothing. A module declares the release its listens stopped being limited in its manifest (`listensLimitedBefore`, Slack's `0.16.0`; carried on the catalog's adapter, catalog snapshot still version 3). A host that knows the function that limits a listen passes it to the check (`limitingFunction`, `CheckOptions.limiting_function`), and the warning then carries an unsafe fix that imports it and adds the checks to the listen's last hop.
- **Breaking, from 0.16.0: Slack's `drop_own_messages` setting is refused.** It lived in the connection's settings, so no upgrade can rewrite it: `listen-fire` refuses a Slack connection that still holds it, naming `` NOT m.`Sent By This App` `` on each listen as the replacement. The refusal is generic: a module's manifest declares `retiredSettings` (`[{ name, instead }]`), and `listen-fire` refuses a connection that holds any setting its module retires, with `instead` in the message.
- `listen-fire` keeps a host function's answer for at most five minutes, whatever its `maxAgeSeconds` declares: an invalidation reaches only the process that started the module.
- A checker diagnostic that came from an imported library names it in `file` (as the checked file's import writes it), beside the message that names it too: a host tells a library's fault by the field, never by reading the message.

## [0.15.3] - 2026-11-11

A patch of 0.15; it reads the same pins (`0.15.x`). What lands can say who acted (`Actor`), Slack can drop the app's own messages, and the catalog, the editor and the checker's messages spell types and places one way. No program's meaning or check result changes.

- `listen-fire` gives what lands an `Actor` when its module reports who acted (`getActorCandidates` or `extractActor`): `Id`, `Email`, `Domain`, `Phone`, `Name` and `Proven`, absent when nobody is named, read by a filter and a run like any field (`docs/contracts/actor-field.md`). A manual run's `Actor` is its caller. It is written before an arrival is judged; an opaque identity asks the module's `getActorCandidates` only when a movement in the project says `Actor`, and a lookup that fails leaves a filter reading it `Arrival Not Judged`. The language names none of it. A module with a field called `Actor` of its own keeps it: `listen-fire` adds nothing there and says so once, and a saved project is never refused for the name.
- Slack, Telegram, Attio, WhatsApp and Granola say `proven` for the actor they name, and email does not (nothing vouches for a `From` line). Slack has a setting, `drop_own_messages` (off unless `on`), that drops the messages and reactions the app itself makes. Email's `Emails` have `Forwarded Through`, the inboxes a message's forwarding headers name, as a list of text. `module-kit` lets an adapter module declare `settings` in its manifest.
- Adapter protocol 2.9 (additive; an older host ignores it): an actor identity may carry `proven`, true when the module checked that the source system vouches for it. `engine-contracts` exports `normalisedActor` and `ACTOR_FIELDS`, the rule that turns an identity into the `Actor` fields (`Id`, `Email`, `Domain`, `Phone`, `Name`, `Proven`), held to the table in `docs/contracts/actor-field.md`. `PROTOCOL_MINOR` is 9.

- `listen-fire catalog` and `listen-fire modules show` print one notation, the language's own. No program's meaning or check result changes, and no pin moves; only this text does. Nothing in this repository reads the text but its tests.
  - An edge is written as a program hops it, then where it lands: ``-[:`Linked Users`]-> Linked User`` for `Linked Users -> Linked User`.
  - An edge that only reads has no mark. Any other lists all it can do: `[w]`, `[fires]`, `[r fires]`, `[r w]`, `[w fires]`, `[r w fires]`, for `(write only)`, `(listen only)` and `(listenable)`.
  - The `writes` list goes. What a write takes sits on its edge, on its own line: ``-[:Replies]-> Message [w]: Text!, `Reply Markup` ``.
  - A field's marks are `!` required (`*` before), `*` identifying and `~` read only (both new). One legend line at the top of the text says so.
  - A name and a type are spelled as a program writes them: `` `Message Id` `` with its backticks, `text[]` for `list<text>`, `text | null` for `maybeAbsent`, `"open" | "paid"` for `enum(open|paid)`, and a type its module names by that name (`Cron`, not `cron`). A field whose options are another's with a text before each (Stripe's `Type`) lists them all, for `enum(invoice.<Kind>)`, which no program could write.
  - `modules show --json` keeps its shape, each `type` spelled as above. A collection gains `description` where its module gives one.
- The editor's hover and completion (`listen-fire lsp`, the Zed extension, the wasm `language_query`) type a walk with the checker's own typing and write what is at its landing in the catalog's notation. No program's meaning or check result changes.
  - A field is written ``Name! text``, with the catalog's marks and a program's type spelling: `text[]` for `list of text`, `text | null` for `text (or absent)`, `"a" | "b"` for `enum (a | b)`. Completion's label stays the name; this is its detail. A hover's field reads `Name!: text`, and its field list puts required and identifying fields first and marks a field only a write gives `(write only)`.
  - An edge is written as its hop with all it can do: `-[:Reactions]-> Reaction [w fires]` for `→ team.Reaction`, `-[:Invocations]-> Invocation [fires]` for `only announced: a listen ends here`, `[r fires]` for `a listen can end here, or walk on`. A hover's `Walk on:` list is written the same way, and an edge only written to now says where it lands.
  - A hop's `WHERE` narrows what is offered after it, and a `WHERE` still being written no longer stops completion. Fields and edges of a run's own nodes, extracted records and a write's handle are offered too.
- The checker's messages spell a type and a place the way the catalog and the editor do. No program's meaning or check result changes, and no pin moves; only the text of messages does, and every diagnostic keeps its code.
  - A type is written as a program writes it: `text[]` for `list of text`, `text | null` for `text (or absent)`, `"a" | "b"` for `enum (a | b)`, `dict(text)` for `dict of text`, and a closure as `(n: <number>) => <text>` for `a closure returning text`.
  - A place is said by its type's name: `Company` for `crm.Company`, `` `Deal Row` `` with its backticks, `Company | null` for `crm.Company (which may be empty)`, a union its module names by that name (`Subject`) and one a walk narrowed by its members (`Memo | Remark` for `crm.Memo or crm.Remark`). A write's handle keeps its words with the type's name: `a Poll write handle` for `a p write handle`.
  - The field an extraction's annotation may borrow its type from is said as a program addresses it: `crm-[:company]->.Stage` for `crm.company.Stage`.
  - The wasm `standard_library` export's `returns` and its `describeFieldType` helper spell types the same way, as does the run note for a plugin that hands back a value of another type than it declares.
- `listen-fire catalog '<address>'` prints one connection (`'@lf/slack:team_workspace'`) or one place in it (`'@lf/slack:team_workspace-[:Channels]->-[:Messages]->'`): its description, its fields, and each edge leaving it with the fields where it lands. An address is what a program writes (a position as `connect` writes it, a `#name` for a project's own module), and the parser and the checker read it as one, so a walk follows any edge, a hop can have a `WHERE`, and a misspelt edge lists the edges there are. A refused address prints what refused it and exits 1. Only the module the address names is started. `--json` with an address is refused until its form is designed.
- The engine artifact answers a describing query, `describe_query` (wasm, additive), and `@listen-fire/movement-lang` binds it as `describeCatalog` and `describeAddress`: what a catalog snapshot holds, or the one connection or place an address names, as the description `listen-fire catalog` prints, in JSON. Every name, type, hop and mark arrives spelled; a caller chooses how much to show (fields per place, per landing, enum options). An address is read and checked as `listen-fire catalog '<address>'` reads one, so a misspelt edge comes back as the checker's diagnostic. The authoring tools (`@listen-fire/authoring-mcp`) describe systems through it ([its changelog](packages/authoring-mcp/CHANGELOG.md)). `listen-fire catalog '<address>'` with a walk past its last hop now prints the refusal under `MOV_PARSE`.

## [0.15.2] - 2026-11-05

A patch of 0.15; it reads the same pins (`0.15.x`). A run that recurses too deep ends with `MOVENG_CALL_DEPTH` instead of taking the process down, and runners sharing a secrets module share each webhook. The bundled `linkedin-research` plugin finds text about a person more cheaply, with an optional `context` input and an optional `activity_text` output ([its changelog](modules/web/CHANGELOG.md)).

- A recursion can no longer take the process down. Past about 500 calls on a release build, or about 20 on a debug build (so before the default limit of 32), `listen-fire` overflowed its stack and aborted, ending every run in the process, instead of ending the run with `MOVENG_CALL_DEPTH`. The native engine now runs on more stack as calls nest, so the limit is what stops a run, at any setting, whatever the recursion goes through. A limit still costs what it allows: about 90 KiB of memory a call, and a run's time grows with the square of its depth (twelve minutes to reach 10,000 on a release build); `docs/contracts/run-limits.md` says so. A value nested too deep is the same bug by another route, and now has the same answer: letting one go never overflows, and one past 3,000 levels is refused as it crosses to the host (no deeper one ever crossed) rather than aborting. The native engine now builds `stacker`, which compiles a little assembly through `cc`: building `listen-fire-engine` (as a dependency too) needs a C compiler on every native target. The WASM engine's stack cannot grow, so past what it holds (about 240 calls of a plain recursion, far fewer of one with large frames) a run now ends with the same `MOVENG_CALL_DEPTH`, saying the engine's stack ran out, rather than the host's error for a crashed engine; the stack goes from 2 MiB to 3 MiB, so that everything that fitted still does.
- `listen-fire` carries a value nested up to 3,000 levels, the cap above. Past about 40 levels a run used to fail with "the Rust engine's answer N is not JSON". A value nested more than 64 levels deep is kept in a run's history as its JSON text (`returned` is `{ "json" }`), since the history's readers refuse JSON nested past 128. A host or script that reads `returned.value` from `runs show --json`, or a write's `values` from `writeRecords`, finds no `value` for such a value: it reads `json` (a string) and parses it. Nothing deeper than about 40 levels was returned at all before, so no value that worked before changes shape.
- Checking a movement of nested closures no longer doubles in time with each level. A closure's body was parsed again for each call around it, to gather old spellings, so twenty nested `map` closures took about a minute to check and a saved text alone could tie up a host; forty, near the grammar's nesting limit, now check in under a second. Which programs are accepted and every diagnostic are unchanged.
- Every request `listen-fire` sends a slot module it fills (store, movements, secrets) carries `hostRelease`, its release (adapter protocol 2.8, additive; an older module ignores it). A module serving runners of several releases, such as a hosted product's store during a move from 0.12 to 0.15, tells their lines apart by it; a request without it did not state its sender's release (a runner before this release, or a host or module that does not set it). `SlotClient` in `@listen-fire/engine/public/module-wire` takes an optional `hostRelease` so a TypeScript host can state its own.
- `MOV_UNKNOWN_POSITION` on a parameter type names the address to write, where the catalog says which one it is. A walk of more than one hop (`<chat-[:Channels]->-[:Messages]->-[:Files]->>`, which 0.12 allowed) names the record it lands on, `<chat-[:File]->>`. A hop naming a position the connection no longer has, on a connection with only one (a 0.12 `@lf/system` event kind), names that one, `<sys-[:Event]->>`. Neither is rewritten unasked: the parameter was untyped before 0.13, and a kind's position widens to every event. `listen-fire upgrade` lists the rewrite and applies it with `--all`.
- `listen-fire upgrade` settles a project in one call. An importer is checked through the library it imports, and it was checked against the library as it was before its rewrite, so a fix inside a library cleared its importers' errors only on a second call. Each round now checks every file against the others as rewritten, until a round rewrites nothing; a round that keeps rewriting is refused, naming the files, and nothing is written.
- **A secrets module that does not answer can no longer freeze `listen-fire`.** Any one call to a secrets module now fails after 60 s, or after `LF_SECRETS_CALL_TIMEOUT_MS`, as a module that refuses connections does. Before, one that accepted a call and never answered stopped the doors and the drain, and only SIGKILL stopped the process. Why: a runner on a shared module now calls it every few minutes.
- **A token refresh keeps a rotated refresh token when another runner's holder write moved the credential's version during the token call.** It writes again at the new version. Other conflicts are refused as before.
- **Runners sharing a secrets module now share each webhook.** Two `listen-fire serve` processes on one credential used to remove each other's webhooks, since each removed whatever its own listens did not want, and two starting at once registered two. Each now says it holds a webhook in the credential's `webhook_holders`, under a lease it renews, so a registration never replaces an identical webhook or narrows what is registered, and the last holder to leave removes it. A holder that dies lapses, and a live runner then removes what only it wanted. A runner renews on a timer of its own, so a long drain cannot cost it a webhook. A lone runner, and any runner on the secrets file, behaves as before, except that after a crash a lone runner on a shared module takes up to about 20 minutes to act on a changed `publicUrl` or a removed listen. No pin moves. A `listen-fire` from before this patch does not follow the rule: the contract says what a deployer must do ([A webhook several runners share](docs/contracts/adapter-protocol.md#a-webhook-several-runners-share)).

## [0.15.1] - 2026-11-03

A patch of 0.15; it reads the same pins (`0.15.x`). `listen-fire example` answers two more things: listening for a Stripe failed payment and reading its invoice, and calling an MCP tool and reading its answer. The handbook's index lists each system chapter's sections, so a section can be read on its own. The repository's example projects and the deploy image's default project are upgraded to the 0.15 pin; 0.15.0 refused them.

## [0.15.0] - 2026-11-03

A new compatibility key. A value that may be empty says so: Airtable and Google Sheets fields that can be blank, `coalesce`, and every built-in that can answer nothing are typed with `| absent`, and a read that needs a value is refused until it is tested or given a fallback. Words an expression reads as itself (`true`, `null`, `in`, …) are never names. Inside a walk's brackets a built-in is spelled as it is outside them (`Text.lower`, not `LOWER`). Order-dependent operations need an order wherever a collection comes from a walk. New: `Dict.keys`, `Dict.values`, `Dict.entries`, `List.distinct`, `Date.daysBetween`, and `listen-fire example`. **Which pins it reads:** `0.15.x` only; a project or automation pinned to `0.14.x` is refused by name ("validate it under 0.15.0 and upgrade it"). **To upgrade:** run `listen-fire upgrade`; it rewrites the walk spellings and lists each refusal it leaves for you, with its fix. See `docs/language/migrating-to-0.15.md`.

### Breaking (0.15.0)

A new compatibility key: 0.15.0 reads `0.15.x` pins only, and refuses a project or automation pinned to `0.14.x` by name ("validate it under 0.15.0 and upgrade it"). Each change below is refused or diagnosed under the new key; `listen-fire upgrade` moves the pin once the program checks clean.

Guide: [`docs/language/migrating-to-0.15.md`](docs/language/migrating-to-0.15.md), with each change before and after.

- **A name is never a word an expression reads as itself: `true`, `false`, `null`, `and`, `or`, `not`, `in`, `contains`, `exists`, `if`, `then`, `else` and `end`, in any letter case.** `true = 5` is refused (`MOV_V5_HIDES_BUILTIN`, as a core word is), and so is a parameter, an alias or a function so named. Introduced by 0.15.0, a new compatibility key, since 0.14 accepts them.
  - Why: the expression grammar reads each of these words as itself, so a value bound to one is never read back. 0.14 checked `true = 5` clean, and every later `true` was the literal; `in = 1` bound a name no expression could read. TypeScript refuses `true` as a name for the same reason.
  - `exists`, `if` and `else` were refused already as spelled in lower case; any other case (`If = 1`) now is too.
  - The refusal suggests a name (`theTrue`) and lists every word that can't be a name, these among them. The handbook's reference lists them too.
  - The fix, by hand: rename the value where it is bound and where it is read.

- **An Airtable field that can be empty is typed `T | null`, and so is a Google Sheets cell.** Airtable leaves an empty cell out of a row ("Returned records do not include any fields with empty values, e.g. "", [], or false", its list-records reference), so a read of a text, number, date, single select, collaborator, barcode, formula, rollup, AI text or last-modified field, the primary field among them, may be absent: `r.Amount > 0` is refused (`MOV_ABSENT_REQUIRED`), and so is `Name: r.Title` in a write and `List.groupBy(rows, (r) => r.Owner)`. A checkbox left out is read as `false` and stays a boolean; a multiple select, collaborators, attachments, a lookup and linked rows left out are read as `[]` and stay lists; an autonumber, a count (0 is no "empty" value), the created time and the creator are always there. A Google Sheets table's every column may be absent on a read (a blank cell, whether the values API leaves it out or answers `""`), as may a named cell's or an addressed cell's `Value`. Introduced by 0.15.0 with `@lf/airtable` and `@lf/google-sheets` minor releases that need it, since 0.14 accepts these programs.
  - Why: the catalog typed every such field as always there, while an empty cell read as nothing, so a program checked clean and failed the run on the first empty cell (a held-out run grouped tickets by an `Assignee` some rows left empty).
  - What a run reads changes for a checkbox and a list field: an unchecked checkbox was absent and is now `false`, an empty list field was absent and is now `[]`, including in a change's `Current` and `Previous` and a listen's `WHERE`.
  - A write still gives such a field a value: a field a record may not hold is typed `T | null` where it is read and `T` where it is written (`mayBeAbsent` is a read's promise, in `listen-fire`'s projection and the engine package's).
  - The fix, by hand: test the field (`r.Amount != null && r.Amount > 0`), give it a fallback (`coalesce(r.Owner, "Unassigned")`), or write it with `?:` to leave the target unset.

- **`coalesce` is typed as TypeScript types `a ?? b`: the union of what each argument it reaches holds.** `coalesce(i.Text, [])` is a text or an empty list, so `map` over it is refused (`MOV_COLLECTION_OP_NOT_A_COLLECTION`); `coalesce(n, "n/a")` is a number or a text, so `+ 1` on it is refused (`MOV_ARITH_NON_NUMERIC`). An argument that is always there is the last one reached, as `a ?? b` is `a` where `a` is never null: `coalesce(co, "x")`, `co` a write's record, is that record. The answer may be absent only where every argument reached may be. Introduced by 0.15.0, a new compatibility key, since 0.14 accepts these programs.
  - Why: 0.14 typed a `coalesce` of arguments of different kinds as unknown, and every later check on the value said nothing. A held-out authoring run wrote `held = coalesce(i.Text, [])` then `map(held, …)`: it checked clean and failed at run time whenever `Text` was there.
  - Arguments of one kind type as before: `coalesce(x.Tags, [])` is a list of text, and an enum with a text fallback is text.
  - The fix, by hand: give `coalesce` a fallback of the kind the value has (`coalesce(n, 0)`), or convert first (`coalesce(Text.from(n), "n/a")`).

- **A `List.groupBy` or `List.keyBy` key that may answer nothing is refused** (`MOV_DICT_KEY_MAY_BE_ABSENT`, an error; 0.14 warned of it). `List.groupBy(tickets, (t) => t.Assignee)`, where `Assignee` may be empty, fails the run at the first member without one, so the checker refuses it where it is written, as TypeScript refuses `string | undefined` where an object key is needed. Introduced by 0.15.0, a new compatibility key, since 0.14 accepts these programs.
  - Why: the warning was added within 0.14 because an error would have refused programs 0.14 accepted. With the Airtable fields that may be empty now typed so (below), grouping rows by such a field is the common case, and it fails the run.
  - The fix, by hand: give the key a fallback, `(t) => coalesce(t.Assignee, "unassigned")`. `listen-fire upgrade` does not add one: the fallback names a group, which is the author's to choose.

- **A built-in that can answer nothing types its answer `T | absent`, exactly when it can.** Given a value that may be absent, `Text.trim`, `Text.lower`, `Text.upper`, `Text.from`, `Text.slug`, `Text.pairs` and `DateTime.at` answer `T | absent`; so do `Date.from`, `DateTime.from`, `DateTime.toIso`, `Date.addDays`, `Date.format` and `Date.daysBetween`, given such a value or text (which may read as no date); and `Text.regexExtract`, `Currency.numberFromFigure` and `Currency.codeFromFigure` always do. Given a value that is there (a date or datetime, for the date functions), each answers `T` as before. So `Date.addDays(Date.parse(m.Subject), 7) < today` is refused (`MOV_ABSENT_REQUIRED`), and so is `Description: Currency.codeFromFigure(m.Body)` in a write. Introduced by 0.15.0, a new compatibility key, since 0.14 accepts them.
  - Why: 0.14 typed each answer as always there while the run answered null, the hole 0.15 closes for `coalesce` and for fields that may be empty. A null read where a value is needed goes on without a word: under the ordering the engine follows, `null < 14` is true, so an event with no date read as less than two weeks away.
  - `Date.addDays` and `Date.daysBetween` read the same day out of the same text: the calendar date written at its start, any time of day and offset dropped (`"2026-03-12T00:30+01:00"` is the 12th). What `Date.addDays` answers is unchanged.
  - The fix, by hand: test the value before the call (`if (d == null) { fail("…") }`), give the answer a fallback (`coalesce(Currency.numberFromFigure(m.Body), 0)`), or write it with `?:` to leave the target unset. `listen-fire upgrade` adds no fallback: it is the author's to choose. Guide: `docs/language/migrating-to-0.15.md` section 8.

- **`first`, `[0]`, `Text.join` and `reduce` over the records a block answers from a walk with no `ORDER BY` are refused** (`MOV_FOLD_NEEDS_ORDER`), as they are over the walk itself. `ns = c-[p:People]-> { return p }` then `first(ns)` takes an arbitrary person. So is a list literal that spreads a collection in no order: `Text.join([...ns], ",")`, `first([a, ...ns])` and `xs = [...ns]` then `reduce(xs, …)` are refused as `Text.join(ns, ",")` is. A spread of an ordered collection (a walk with `ORDER BY`, a `sort`) keeps its order. Introduced by 0.15.0, a new compatibility key, since 0.14 accepts these programs.
  - Why: 0.14 refused them over a block that answered values (`{ return p.Name }`) but not over one that answered the records themselves, which the checker holds on the name rather than as a list. And it read every list literal as ordered, so spreading the answers into one hid their order: a spread keeps the order of what it splices in, and members in no order leave no position meaning anything.
  - The fix, by hand: order the walk (`c-[p:People ORDER BY p.Name]->`), `sort` the answers, or write `only(…)` where exactly one is meant.

- **Inside walk brackets a built-in is spelled as it is outside them: `Text.lower(c.Name)`, `Text.trim(…)`, `Number.round(…)`, `coalesce(…)`, `exists(…)`.** The walk words 0.14 read there in any letter case (`LOWER`, `UPPER`, `TRIM`, `LENGTH`, `ABS`, `ROUND`, `FLOOR`, `CEIL`, `DATE`, `DATETIME`, `NUMBER`, `COALESCE`, `EXISTS`) are refused (`MOV_V5_SPELLING`: "inside walk brackets `LOWER` is written `Text.lower`, as it is outside them"), where 0.14 refused the everyday spelling there. The logic words stay as they are: `AND`, `OR`, `NOT`, `CONTAINS`, `IN` and `IS` inside the brackets, `&&`, `||` and `!` outside. Introduced by 0.15.0, a new compatibility key, since 0.14 accepts the walk words and refuses the everyday spelling.
  - Why: one function had two spellings, chosen by where it was written, and authors wrote the everyday one inside a `WHERE` and were refused.
  - Nothing a run does changes: `Text.lower(c.Name)` inside the brackets reads into the very predicate `LOWER(c.Name)` did, so a host or an adapter that receives the walk's filter receives the same one.
  - The refusal carries the rewrite, and it keeps what the program does, so `listen-fire upgrade` applies it unasked.
  - `LENGTH(m.Tags)` of a list is refused with `count(m.Tags)`, as it is outside the brackets; of text, with `Text.length(m.Text)`. `listen-fire upgrade` leaves the list's for the author: `count` reads into a fold, not into the walk word's function, so the predicate a host receives would change. `Text.length(m.Tags)` of a list inside the brackets is refused (`MOV_BUILTIN_ARG_TYPE`), as it is outside them.

### Added

- **`listen-fire example <words>`: unsure how to write something? Ask in your own words, get a few lines doing it.** `listen-fire example create or update` answers with the snippet that does it, under a comment saying what it does, and at most one more comment where the code cannot speak; never more than three examples, and one when one clearly answers. With no words it lists what every example does. The 55 examples cover listening, the schedule, writing, walking, absence, grouping, dates, text, extraction and waiting, each with the words authors were seen to ask with ("dict keys entries groupBy", "if then else expression", "connect airtable base"). Every one is checked: by the handbook's tests against its catalog, or, where it names Airtable, by `listen-fire check` against the fake. The authoring tools serve the same lookup as `showExample`, and the handbook's front page points at both.
- **A dict lists its keys: `Dict.keys(d)`, `Dict.values(d)` and `Dict.entries(d)`.** Each answers a list, always present, in no order: a dict holds its keys as a set, as a walk answers its records. So `first`, `Text.join`, `reduce` and `xs[0]` over one are refused unsorted (`MOV_FOLD_NEEDS_ORDER`), and `sort(Dict.keys(by))` gives an order. They are typed by the dict: over `by = List.groupBy(rows, (r) => r.who)`, `Dict.keys(by)` is a list of text, `Dict.values(by)` a list of the groups, and `Dict.entries(by)` a list of `{ key, value }`, so `map(sort(Dict.entries(by), (e) => e.key), (e) => "${e.key}: ${count(e.value)}")` is a line per key with its count. Anything but a dict is refused (`MOV_BUILTIN_ARG_TYPE`). Agents writing a digest grouped with `List.groupBy` and then searched for a way to list the keys; there was none.
- **`List.distinct(list)`** answers each value once, two the same when `==` says so, kept where each first appears: a list in order stays in order, and one in no order stays in none. It takes plain values (text, numbers, dates), as `List.sum` does.
- **`Dict` is a namespace, so it can't be a name.** A program that binds `Dict` (`Dict = …`, exactly so spelled) is refused with `MOV_V5_HIDES_BUILTIN`, as one binding `List` is; and an ALL-CAPS `LIST` or `DICT` read with a dot is now read as the function family. The language search, the reference and the hover list the four functions.
- **`Date.daysBetween(from, to)`: the number of days between two dates.** It answers the whole calendar days from `from` to `to`, negative when `to` is the earlier, so `Date.daysBetween(Date.today("Europe/London"), event) < 14` is "less than two weeks away". Each argument counts as the calendar date written at its start, any time of day and offset dropped, exactly as `Date.addDays` reads its date, so `Date.daysBetween(d, Date.addDays(d, n))` is `n`. It takes what `Date.addDays` takes (a date, a datetime, or text that reads as one; anything else is refused with `MOV_BUILTIN_ARG_TYPE`). It is `number` when both arguments are dates or datetimes that are there, and `number | absent` when either may be absent or is text, so ordering on it is refused (`MOV_ABSENT_REQUIRED`) until it is tested or given a fallback. Subtracting two dates (`MOV_ARITH_NON_NUMERIC`) now points at it as well as at `Date.addDays`. `listen-fire example days between two dates` shows it.
  - Why: agents writing "priority is Urgent when the event is less than 14 days away" asked for the days between two dates. Dates can't be subtracted, and no built-in gave the difference, so they rebuilt it from `Date.addDays` and `<`.

### Changed

- **The handbook's `patterns#group-and-count` groups one level with `List.groupBy`**: `lines = map(sort(Dict.keys(by)), (a) => "${a}: ${count(by[a])}")`. Grouping deeper than one level (each person's repositories, then the issues in each) still files the records under one record per key in the run's own graph and walks those. The built-ins reference no longer says a dict never lists its keys.
- **`MOV_FOLD_NEEDS_ORDER` no longer names a call written in place as `''`.** `Text.join(map(…), ", ")` over a collection in no order said `'' comes back in no particular order`; it now says "this collection".

- **A value that may be absent is reported once, however many fields are read through it.** `MOV_ABSENT_REQUIRED` used to report each read: twelve errors for a program that read seven fields of one invoice in eight places. Reads through one name, in one function, are now one error at the first read. It names each field and line once, and suggests the one test that answers them all, `if (invoice == null) { fail("…") }`. Its fix is every read's `?.`, so `listen-fire upgrade` and an editor's quick fix place them all at once. A value read once, a read inside a walk's `WHERE` and a read through a call's result keep their own message. Nothing the checker accepts or refuses changes.
- **Binding a word the language keeps says what to do.** `link = …` used to answer `'link' is reserved; pick another name`, and `all = …` that it "would hide the core word `all` — not yet allowed". Each now suggests a name (`theLink`, `theAll`) and ends with every word that can't be a name: the words that start a statement, the core words (`all`, `count`, `first`, …) and the namespaces (`Text`, `List`, …). `return = …` gets the same message, where it used to fail as an unexpected `=`. Which words are refused is unchanged.
- **The handbook's front page shows the forms authors reach for.** One checked program shows a parameter typed by the record a listen lands on (`<gh-[:Notification]->>`, a GitHub notification), the record `only` found off it tested before it is read, mail sent through a mailbox connection, and a post to a channel found by name inside the block over it. Its system is one neither of the comparison's recorded programs connects. The page also lists the words that start a statement.
- **`listen-fire catalog` prints text; `--json` prints the snapshot.** The text is each connection the project holds, whether a movement connects it or not (an author with no program yet sees what can be connected), in the notation of `listen-fire modules show`: its record types with their fields, edges and writes, its live types included (an MCP server's tools, a CRM's fields), and the `connect` line that makes it. `--json` describes the same connections: a credential no movement names is now described there too (`check` still asks only about the credentials the files name). A connection that cannot be described (its server down, its token refused) hides no other: every other connection is printed, then `connection <name>: could not be described: <why>`, and the exit is 1; with `--json` the snapshot holds the others and that line goes to the error output. The text is about a seventh of the JSON (11,325 characters against 81,967 for a project connecting Stripe, Gmail, Slack and an MCP server). A script that read `listen-fire catalog` as JSON passes `--json`.
- **The catalog text lists an enum once.** An enum field whose options are another enum field's of the same record type, each with one text before it, is printed by that field: Stripe's `Type enum(invoice.<Kind>)` where it listed all seventeen `invoice.…` options beside `Kind`'s. `listen-fire modules show` prints it the same way. `--json` is unchanged.
- **The catalog text names the always-connected `cron` and `manual` in a few lines each**: where a walk or listen starts on them, then each record type that lands in one line (`Tick: Fired at date, Schedule cron, Zone timeZone`), and the handbook's chapter on each (`system:cron`, `system:manual`) for the listens written out. A scalar its module parses (a schedule, a zone) is printed as the text it is written in, in `listen-fire modules show` too, where it said `owned`. With the enums, and with Stripe's sentences on its amounts added, the comparison project's catalog text (Stripe, an MCP CRM, Gmail and Slack) went from 11,863 to 10,981 characters.
- **`listen-fire runs show` says what each record of the event is**: the first sentence of its record type's description, as the catalog text shows it, beside the record. An invoice says its amounts are in major units of its `Currency` (490 usd is $490, not cents).
- **`@lf/stripe` says its amounts' units where a reader looks.** A customer's, an invoice's and a charge's description now says in its first sentence that their amounts are in major units of their `Currency`. That sentence is what the catalog text, `runs show` and `modules show` print for a record type. The amounts are unchanged.
- **`listen-fire runs show <run-id>` prints text; `--json` prints the document.** The text says the run's status and error, the event once (each record that arrived, with the fields its record type declares), one line per write and per trace entry, what the run is parked on, and its attempts when there were several. A script that read the indented JSON passes `--json`.
- **`listen-fire modules show` marks the edges a listen starts on** (`(listenable)`, `(listen only)`), shows the edges only listened to (Stripe's `Changes`), and names the fields a read must pin (an MCP tool's arguments).
- **`listen-fire run` says what each write wrote.** After the run's line (`completed — 2 write(s)`) and what it returned, a line per write, as `listen-fire runs show` lists it: the action, the module and record type it went to, the record, and the values it set (`create airtable Digests rec1: {"Open Tickets":5,…}`). It matters most under `--ephemeral`, which keeps no run to show afterwards. A write into the run's own graph says so (`create people in the run's own graph: {"name":"Priya"}`) where it said `local … (not committed)`. A dry run's writes are these lines, marked `(not committed)`; the raw `dry run, not written: {…}` lines are gone. `--json` lists them as `writeRecords`. A worker's log (`listen-fire drain`) still shows only the counts.
- **The catalog text says how a connection is put in a position, and what it then is.** A connection with no position, of a module that declares one (an Airtable base), shows none of the record types that position holds: Airtable's tables appear only once a program connects at a base. Its text now says so beside its `connect` line: the connect with the setting (`c = connect `@lf/airtable` using my_airtable { base: "Pipeline Tracker" }`) and the values the connection listed, that each thing the base holds by name is then an edge off the connection (`c-[:<its name>]->`), and that the catalog lists them once a program connects so. The setting, its label and its values are the module's own (its `positionArgs` and its describe).
- **The handbook shows how to group and count through the run's own graph.** A new recipe (`patterns#group-and-count`) makes a line per distinct value with its count: each record is filed under one record per key in the run's own graph (`unique by`), then the keys are walked in order and each one's records counted. The language search finds it for "group", "distinct", "count per", "keys" and "dict keys". The built-ins reference says at `Text.join`, `reduce` and `first` that a walk answers a set, in no order, so `sort` or `ORDER BY` gives one; `List.groupBy` says a dict never lists its keys, and points at the recipe.
- **A `List.groupBy` or `List.keyBy` key that may answer nothing is warned of where it is written** (`MOV_DICT_KEY_MAY_BE_ABSENT`, a warning): `(t) => t.Done ? null : t.Owner` fails the run on the first member whose key is absent. Give it a fallback, `coalesce(…, "none")`. It is a warning, so every program this release accepted it still accepts. The run's refusal of a key that answered nothing no longer says the checker should have caught it: a field the record leaves empty answers nothing, and no check sees that. It says to give the key a fallback.

## [0.14.2] - 2026-11-02

A patch release of the 0.14 line: it reads the same pins as 0.14.0 (every `0.14.x`). Airtable listens narrowed to a base or table work on every host.

### Changed

- **An Airtable change carries its base and table, so any host judges a listen narrowed by them from the change alone.** `@lf/airtable` reads the base's and its tables' names from Airtable's meta API at the door and keeps them a minute, so a rename is carried within a minute with no schema webhook, and each change's `parents` hold a `Base` and a `Table` with `Id` and `Name`. The judge now judges an earlier hop against the record a change carries for it, even where `listen-fire` also lists that hop's members, so a host that lists none (the embedded host, the hosted product) accepts `listen to at-[b:Bases WHERE b.Name == "Hiring"]->-[t:Tables WHERE t.Name == "Deals"]->-[c:Changes]-> fire onDeal`. It reads each hop's carried record by its record type where the record in its place is of another type, so a change, which carries its base on every connection, judges a listen on a connection positioned at the base (`hiring-[t:Tables WHERE t.Name == "Deals"]->-[c:Changes]->`) by the table it carries: `listen-fire` lists no tables for that listen and registers no webhook on the base's schema.
- **Every Airtable listen starts afresh once after upgrading.** Its plan now holds what its changes carry, and a listen is known by its plan, so on the first `listen-fire serve` after upgrading:
  - a paused Airtable listen resumes once (the loop breaker pauses one that loops again); pause it again with `listen-fire listens pause` if you paused it yourself;
  - `listen-fire listens replay` of a delivery from before the upgrade runs its changes again;
  - new Airtable events are unaffected: each runs its listens once, as before.

## [0.14.1] - 2026-11-02

A patch release of the 0.14 line: it reads the same pins as 0.14.0 (every `0.14.x`) and changes the meaning of no program.

### Fixed

- **The module handbook sections keep the handbook's prose rules, and their example programs are checked.** The Slack, Telegram, WhatsApp, Forms and Webhook sections are reworded, the WhatsApp button example names its credential (`connect `@lf/whatsapp` using team_whatsapp`), and the handbook's own tests now run the prose and example checks over every module section, so a host that runs them sees nothing new.
- **The knowledge-graph handbook fixture describes each record type's `Changes` edge**, as a 0.13 host's graph module declares it.
- **`RemoteAdapter.preprocessInbound` is typed as the wire answers it** (`{ events, arrivals?, checkpoint? }`), and the engine-contracts `Adapter` type takes an edge's subscription inputs (adapter protocol 2.6).
- Tests read the release's compatibility key, so a version bump no longer breaks them.

## [0.14.0] - 2026-11-02

A new compatibility key. A field is never read through a value that may be missing: write `?.`, or test it with `exists` first. A walk off a union lands on one of its members, narrowed with `is`. `lazy` and the loop guard slot are retired. **Which pins it reads:** `0.14.x` only; a project or automation pinned to `0.13.x` is refused by name ("validate it under 0.14.0 and upgrade it"). **To upgrade:** run `listen-fire upgrade`; it rewrites the reads it can, holds the pin on anything you must change by hand (`lazy`, a configured loop guard) and lists each. Let runs paused under 0.13 holding a `lazy` walk finish first.

### Breaking (0.14.0)

Guide: [`docs/language/migrating-to-0.14.md`](docs/language/migrating-to-0.14.md), with each change before and after, and what `listen-fire upgrade` rewrites or leaves to you.

- **A field is never read with `.` through a value that may be missing, wherever the value comes from**, as TypeScript refuses `x.F` under strict null checks where `x` may be undefined. 0.13 refused it through a change's row and a map member. 0.14 refuses it too through a graph record that may be missing (`t = only(…)`, `first(…)`, a named `match`, then `t.Name`), through a call's result (`only(…).F`) and through an index read (`l[1].F`, `d["a"].F`), with `MOV_ABSENT_REQUIRED`. In 0.13 these read absent and checked clean, so a lookup that found nothing went unseen.
  - `x?.F` is added. It reads a field through a value that may be missing, and is absent when the value is, so `x?.F == null` holds then. It runs exactly as `x.F` ran in 0.13.
  - Narrowing still proves a value present: `exists(x)`, `x != null`, an `if`, a guard clause. `x?.F != null` proves `x` present too.
  - An index read at a literal is narrowed by what it reads: `exists(l[1])` or `l[1] != null` proves every later `l[1]`. `exists` takes an index read at a literal from 0.14 (`exists(l[1])`, `exists(d["a"])`); a call's result is still tested with `!= null`.
  - A map's member is one entry however it is spelled, as in TypeScript: a test of `d["a"]` proves `d.a`, and a test of `d.a` proves `d["a"]`.
  - The refusal carries a safe rewrite, `.` to `?.` at the refused read. It keeps what the program does, so `listen-fire upgrade` applies it unasked: `only(walk).F` becomes `only(walk)?.F`, and a presence test `x.F != null` becomes `x?.F != null`, which narrows `x` as before.
  - Not added: `?.` through an edge (`x?-[:E]->`). A walk off a record that may be missing stays refused; walk it inside `if (exists(x)) { … }`.
  - **Which pins it reads.** `0.14.x` only: the compatibility key moves, so a project or an automation pinned to `0.13.x` is refused by name ("validate it under 0.14.0 and upgrade it"). `listen-fire upgrade` rewrites each refused read and moves the pin.
  - **For embedders.** A lowered field read written with `?.` carries `optional: true` (`engine-contracts`' expression schema; omitted when false). The engine evaluates it as a plain read. The wasm artifacts are rebuilt.
  - The language server completes field names after `?.` as after `.`, and after a field holding a record (`c.Previous?.`).
  - `listen-fire upgrade`'s warning about a wait's captured value names a read as written (`founder?.Email`).

- **The loop guard slot is removed.** `listen-fire check` and every command that opens a project refuse an `lf.yaml` naming `core.loopGuard`, and a core module whose `lf-external.yaml` or manifest says `slot: loopGuard`, by name: "the loop guard slot is retired: remove it; the loop breaker (lf.yaml's loopWindow and loopDepth) replaces it". Why: listen-fire stopped calling a guard in the release before, nothing read what one remembered, and the loop breaker caps every chain. Gone with it: `@lf/fingerprint-guard`, `listen-fire --contract-guard` and `--contract-guard-slot`, the slot's contract suite, `loopGuard` from `CORE_SLOTS` (`engine-contracts`), and module-kit's `LoopGuard`. To upgrade: delete `core.loopGuard` from `lf.yaml`, and any guard module from the externals folder.

- **A run's walk off a union lands on one of the members' landings, and is checked there.** Where a union's members land the same edge on different record types (a Person's `Notes` on a Memo, a Company's on a Remark), `crm-[:Subjects]->-[n:Notes]->` lands a Memo or a Remark, as TypeScript's `Memo | Remark`. A read, a walk or a write off it is held to what every one of them has: `n.Text` checks, `n.Mood` (a Memo's alone) is refused (`MOV_UNION_MEMBER_ONLY`), and so is a field none of them has (`MOV_UNKNOWN_PROPERTY`). This holds in a block, a walk bound to a name, `map` over a walk, a walk inside an expression and `exists`. Introduced by 0.14.0, a new compatibility key, since 0.13 accepts these programs.
  - Why: 0.13 typed nothing past such a hop, so every read off it checked clean whatever it named, and a misspelled field failed only at run time. A listen through a union was already checked this way.
  - The fix, by hand: narrow the landing with `is`. `crm-[:Subjects]->-[n:Notes]-> { if (n is <crm-[:Memo]->>) { … n.Mood … } else { … n.Tone … } }` reads a Memo's `Mood` and a Remark's `Tone`; the refusal names the test to write. Or read a field every member's landing has. `listen-fire upgrade` has no rewrite for it: only the author knows what a Remark should give where a Memo's `Mood` was read.
  - An edge whose members land on one record type is unchanged.

- **`is` narrows a value that is one of several records.** `if (n is <crm-[:Memo]->>) { … n.Mood … } else { … n.Tone … }`: inside the arm `n` is the Memo, and in the `else` (and every later arm) the rest of what it may be, as TypeScript narrows `Memo | Remark`. It narrows a walk's landing off a union, a parameter of several record types, and a `? :` or `coalesce` of records of different types; a read, a walk and a write in the arm are held to the member it names. Introduced by 0.14.0 with the walk off a union it narrows.
  - Why: under 0.14 a read only some of the landings offer is refused, and the only way through was to narrow the record walked from and walk again. The value itself now narrows the way any union does.
  - The engine tests the record's own type, so nothing changes in what a run does.

- **An `is` test naming a type the value can never be is warned** (`MOV_IS_NO_OVERLAP`, a new code). `if (n is <crm-[:Person]->>)`, where `n` is a Memo or a Remark, or a Subject tested for a Memo, says the types have no overlap and the test is always false, as TypeScript does. Introduced by 0.14.0. A warning: the program still runs, and the arm never does.

- **Narrowing by `is` continues below an arm that always leaves.** `if (n is <crm-[:Memo]->>) { return n.Mood }` followed by `return n.Tone`: below the `if`, `n` is the rest of what it may be (a Remark), as TypeScript narrows past an early return or a `fail`. It holds where the arm, and every arm before it, always returns or fails, for a value that is one of several records and for a union's record (`s is <crm-[:Person]->>` leaves a Company below). Where the `else` and every arm but one always leave, that arm's test holds below. Introduced by 0.14.0.
  - A read below that used to be refused as `MOV_UNION_MEMBER_ONLY` is now held to the rest: a field only the tested member has is `MOV_UNKNOWN_PROPERTY` there.

- **`lazy` is retired for a closure.** `people = () => crm-[:People]->`, read as `people()`, walks again at every call, as `people = lazy crm-[:People]->` walked again at every read. `x = lazy …`, `return lazy …` and a node entry `files: lazy …` are each refused where they are written (`MOV_LAZY_RETIRED`). Introduced by 0.14.0, a new compatibility key, since 0.13 accepts them.
  - Why: a closure already says "run this when it is read", and its call says where. `lazy` was a second spelling of it, with rules of its own about where it could be read.
  - Replace each `lazy` by hand: `x = lazy W` with `x = () => W`, each read of `x` with `x()`; `return lazy W` with `return W`; a node entry `files: lazy W` with a closure bound beside the node (no node entry walks again at each read), or with `files: W` to keep what the walk lands on when the node is built. The refusal names the closure to write.
  - `listen-fire upgrade` rewrites none of it, even with `--all`, and leaves the pin where it is until each is replaced. A closure's call reads differently from a kept walk where the name is bound whole to another name or passed to a function, so only the author knows which meaning was wanted.
  - The engine no longer runs a kept walk: a program that reaches it unchecked fails by name. A paused run's state moves to version 4, which holds no kept walk; a 0.13 run paused holding one (park state 3) is refused on resume, by name ("this run paused holding a `lazy` walk"). Let such runs finish, or cancel them, before upgrading. Any other 0.13 pause resumes.

- **`triggerEventOf` leaves the engine package's `public/inbound`.** It built the 0.12 trigger, which no 0.13 host makes, and was deprecated in 0.13.1. Build a run's event with `arrivalTriggerOf`.

- **An Affinity opportunity list's change `Field` is an enum of the list's columns.** A listen on `` `List Entry — <opportunity list>` ``'s `Changes` naming a `Field` that is not one of its columns is refused (`MOV_ENUM_UNKNOWN_VALUE`), as on every other list.
  - Why: 0.13 typed it as text, as the list's columns were not on its record type, so a misspelled column checked clean and never ran.
  - The fix, by hand: name one of the list's columns, as the refusal lists them. `listen-fire upgrade` rewrites nothing.

## [0.13.1] - 2026-11-02

A patch release of the 0.13 line: it reads the same pins as 0.13.0 (every `0.13.x`) and changes the meaning of no program that checks under 0.13.0. It mainly fixes what 0.13.0 stopped passing from a module to a run: who acted (Slack, email, Telegram, WhatsApp, Granola and Attio reported nobody, so a host that runs only registered senders dropped their runs), the record a fired record links to (Dealroom, Evertrace), Affinity's changed values and Airtable's ids. It also makes schedules fire on time, lets `connect` name a module without importing it, and stops `listen-fire upgrade` moving a pin past a rewrite that may change behaviour. Adapter protocol 2.7 adds `pollAgainAt` and an arrival's `actor`; a host that ignores them behaves as 0.13.0.

### Changed

- **`connect` names the adapter and the credential itself, so neither is imported.** ``gh = connect `@lf/github` using my_github`` checks and runs with no `import … from adapters` and no `import … from credentials`. Why: an adapter and a credential are only ever named in a `connect`, so the checker types them there. Imports are for plugins and other files.
  - A module installed from a package is named by its package name (``connect `@lf/github` ``), compared whole against the package each installed module came from. Its short name (`connect github`) is refused, with the package name as the fix: one spelling per module.
  - A module that is no package is named by `#` and its name: a project's local command, local file or remote server by its external's name (`connect #acme_crm using acme`), an embedding host's own system by its adapter type (`connect #crm using workspace`). `#` is syntax, as in a TypeScript subpath import: no package name starts with it, so the two never collide. Without `#` (`connect acme_crm`) the name is refused, with the `#` as the fix; how a module runs is the project's `lf-external.yaml`, never its name.
  - An imported alias still names its adapter with neither form, while imports remain.
  - The name after `using` is a credential of the project.
  - Each of the two positions holds only one kind of name, as a type position does in TypeScript, so a binding of the same name does not hide it (``github = connect `@lf/github` using my_github``).
  - **Deprecated:** `import { … } from adapters` and `import { … } from credentials`. Under a `0.13` pin both still check and run as written, and `connect` resolves an imported name first. A later compatibility key will refuse them.
  - The catalog snapshot's `AdapterSpec` gains `package?`, the package the module is installed from, which `listen-fire` fills from each external's `module:`. A host building its own catalog sets it for each module installed from a package, or `connect` cannot name that module by its package name. A reader built before it refuses a snapshot that carries it.
  - `listen-fire` reads what a file connects as well as what it imports: it starts the externals a file connects, routes their listens, and `check` reports a credential named after `using` that the secrets lack (`MISSING_CREDENTIAL`, at the name).
  - The checker's messages name `connect` where they named an import, writing each module as `connect` names it: an adapter or a credential read as a value; a `connect` to an adapter or a credential the project lacks, with the closest name; and the older construction `attio(credentials: acme)` with no import, whose fix is its `connect`. The codes are unchanged.
  - The editor completes an adapter after `connect `, by its package name where it has one, and hover and go-to-definition answer for `connect`'s adapter and credential.
  - The handbook, the docs, the examples and the authoring MCP's guidance show only the form with no import. Their programs that connected the `manual` or `cron` unit now listen to the unit by name.

- **A later hop of a walk reads an earlier hop in a run.** `at-[t:Tables]->-[c:History WHERE c.Id == t.Name]->` runs: each path through the walk names its own Table, so each Table's History is filtered by that Table's own Name. It works wherever a run walks: a block head, a walk inside an expression or bound to a name, `exists(…)`, a walk over a graph's records or an extraction's, past `-[:@old]->`, and in an `ORDER BY`. 0.13.0 refused it (`MOV_HOP_READS_EARLIER_HOP`); that code is retired, and its name is not reused.
  - Why: a listen's walk already gave each path its own names; every walk a run takes now does the same. TypeScript's analogue is an inner loop's condition reading the outer loop's variable.
  - A module is asked each path's own value: the History fetch off Table A is pushed `c.Id == "A"`, and the one off Table B `c.Id == "B"`. A hop that reads no earlier hop is still asked once for every path.
  - A lazy entry's edge named while a walk goes past it (`g-[x:tables]->-[c:History WHERE c.Id == x.Name]->`, where `tables` is `lazy`) runs too: before, the run failed on naming it.

- **A listen through or onto a union is watched.** `listen to crm-[:Subjects]->-[:Notes]-> fire f`, where `Subjects` lands on a Person or a Company, is one listen, watched through each Person's `Notes` and each Company's. Each member's traversal is checked against that member's own edges, so a member whose edge announces nothing is refused by name. Two unions on one path multiply. Everything you see of it is one listen: one line in `listen-fire listens`, one pipeline naming its receipts and its state, one pause and `listens resume`, one `Arrival Not Judged`, one `listens replay` target. An arrival fires it once. 0.13.0 refused these listens (`MOV_LISTEN_UNION_HOP`); that code is retired, and its name is not reused.
  - Why: TypeScript distributes over a union the same way, and every host rule ("each hop lands on one record type") stays true.
  - The fired function's parameter must accept what lands under every member, as a TypeScript parameter accepts every member of a union argument. Where the members land on different record types (a Person's `Notes` on a Memo, a Company's on a Remark), a parameter of one of them is refused (`MOV_LISTEN_PARAM_MISMATCH`), naming the member path whose landing it does not take. Type the parameter by the union of the landings: `n: <crm-[:Memo]-> | crm-[:Remark]->>`.
  - An edge each member announces arrivals on and lists nothing along is held to the rule it has off one record type: a listen ends on it and a wait takes it (0.13.0 refused both as write-only, `MOV_WRITE_ONLY_EDGE`), and any other read is told to wait (`MOV_AWAIT_REQUIRED`).
  - For hosts: the listen's one plan holds each member's traversal (`members`, each hop of one member's that lands on the union saying so, `memberOf`), and its identity is computed once over them. The judge decides an arrival once for the listen; a host resolves each member's heads by that member's traversal, keeps them in the listen's one state, and watches each head by its member's edge ([platform-adoption-0.13.md](docs/contracts/platform-adoption-0.13.md#after-0130)). A plan over no union is unchanged, byte for byte, so its pipeline, receipts and state are kept.

- **A schedule fires on time.** `listen to cron-[t:Ticks WHERE t.Schedule == "30 8 * * 1-5"]-> fire f` runs within about a second of 08:30 under `listen-fire serve`, where it ran up to a minute late. A drain's wake module is told the tick's time, so a scale-from-zero worker starts then. A tick missed while nothing ran still fires once, on the next drain.
  - Why: a schedule is cron's polled `Ticks` edge, and a tick was only seen on the poll after it, up to the poll interval (60 seconds) later.
  - How: adapter protocol 2.7. A poll's answer may say when the edge is next worth polling (`pollAgainAt`), and the host polls it then when that is sooner than its interval, never sooner than a second on. The cron unit answers its next tick. Any polled module may answer it; one that does not is polled on its interval as before, and needs no minor stated: an older host ignores the member ([adapter-protocol.md](docs/contracts/adapter-protocol.md#polled-sources-and-periodic-tasks)).

- `listen-fire upgrade` no longer moves a project's pin past a warning that says the rewrite may have changed what a program does (`MOV_FIELD_MEANING_CHANGED`, `MOV_AWAIT_VALUE_CAPTURED`, `MOV_AWAIT_MAY_HANG`). It applies the rewrites it applied before, leaves `engine:` where it was, lists each warning with a line saying to check it, exits 1, and says that `listen-fire upgrade --all` moves the pin once they are checked. `--all` keeps its meaning and also moves the pin past these warnings. Why: a 0.12 Gmail listen on a custom label id (`Label_12`) was upgraded to compare label names and went live under 0.13 without ever firing; moving the pin is what puts a program live under the new meaning. Release 0.13.1. A comparison of a changed field with values its module says kept their meaning is not warned, so a Gmail listen on `INBOX` or `UNREAD` upgrades and moves the pin without `--all`, and one on a custom label's id (`Label_12`) holds it (catalog `changedFields` gains `unchangedValues`, additive; a module declares it as `changedIn.unchangedValues`). The guide's section 1 says how the pin moves ([docs/language/migrating-to-0.13.md](docs/language/migrating-to-0.13.md)).

### Added

- **A parameter can take one of several record types.** `function noted(n: <crm-[:Memo]-> | crm-[:Remark]->>)` takes a Memo or a Remark, as TypeScript's `Memo | Remark` does. Inside the angle brackets, record types are joined by `|`; a return type and a closure's parameter may be written the same way.
  - Why: a listen through a union fires its function with whatever lands under each member, and a Person's notes may land on a Memo where a Company's land on a Remark. Before, no parameter type could say that.
  - What it offers is what every member has: a field or an edge one member lacks is refused, as for any value that may be one of several records. `A | A` is `A`.
  - A Memo is accepted where `<… Memo | … Remark>` is asked for. A Memo-or-Remark is accepted where a union holding both is asked for, and refused where a Memo alone is (`MOV_CALL_ARG_TYPE`, `MOV_LISTEN_PARAM_MISMATCH`).
  - A function over any table's changes or one table's takes both: `<at-[:Change]-> | at-[:\`Candidates Change\`]->>`.
  - Each member is a record type. A value type (`<text | number>`) is refused (`MOV_UNKNOWN_TYPE_NAME`): a closed set of values is declared as its own `type`. A function a listen fires is typed by records of the listen's own connection.
  - For hosts: a parameter's type in the program tree may be `{ kind: "union", members: [TypeRef, …], span }` ([platform-adoption-0.13.md](docs/contracts/platform-adoption-0.13.md#after-0130)).

- **A type a narrowing makes is known by its name alone.** `function stage_of(c: <hiring-[:\`Candidates Change\`]->>)` checks with no listen or walk in the program narrowing the base's `Tables` to Candidates. Its fields are typed, and so is the row its `Record` reaches; a misspelled field is refused. 0.13.0 refused the type as unknown (`MOV_UNKNOWN_POSITION`) unless something else narrowed to it.
  - Why: the name is the type, as TypeScript's `CandidatesChange` is known wherever it is written. Before, a parameter's type was known only when a walk elsewhere happened to make it.
  - How: listen-fire looks for the name among what the connection's members land on (each table's changes, and the row each change holds), and describes that member as a narrowing walk would. Only the members the connection's root hands over are looked through: for Airtable, a connection positioned at a base (`{ base: "Hiring" }`). A name more than one member lands on stays unknown.

- **A record held as a value can be spread into a map.** `{ ...c.Current }`, or `r = c.Current` then `{ ...r }`, copies the row's fields into the map, each with its declared type, as spreading a map with known keys does. Later members override, a misspelled key is refused as for any map, and a row that may be absent gives fields that may be absent. 0.13.0 refused it (`MOV_MAP_SPREAD_NOT_KEYED`).
  - Why: TypeScript allows `{ ...obj }` of a plain object, and a held record is a plain object type. Nothing else about it changes: it still has no edges and no identity, so no walk, write or record parameter takes it.

- **Who acted rides on the arrival (adapter protocol 2.7).** A module may say who acted where it builds an arrival (`actor`, as `extractActor` answers). The run it fires reads `@actor_*` from it, asking `extractActor` only for an arrival that names none, and a host resolves `@user_*` from it: the module's `getActorCandidates` where it offers one, else the actor as the one originator. The bundled modules that name a sender (Slack, Granola, email, Telegram, WhatsApp, Attio) set it at the door. An older host drops the member, so a module that sets it states no minor. `module-kit` gains `firedActor(event)`.
- **A run keeps what its arrival says.** The event a run is handed carries the arrival's `about` and `actor` beside its landing, and is stamped with the arrival's own `occurredAt`, so the run's writes say when the change they follow happened, not when `listen-fire` heard it (now, for an arrival that names no time). Both hosts build it alike, held to one table (`engine-contracts/conformance/arrival-triggers.json`).
- **The Rust embedding API builds a run from an arrival.** `RunInput::new` takes an `Arrival` (`Landing`, `Actor`, `about`, `occurred_at`) as well as the 0.12 `Event`, so an embedder's run reads `@actor_*` and is stamped with the arrival's time.

- **An Affinity field's change carries its value and says how it changed.** A record's change gains ``Field Change`` (`set`, `changed`, `cleared`) and the value, as Airtable's changes carry theirs: `Current` is the record holding only the changed field, at the value set or changed to, and `Previous` at the value cleared, each typed by the record's own field, so `exists(c.Current) AND c.Current.Status == "Passed"` is checked against Status. Affinity sends no value a change replaced, so a filter reading `Previous` on a `changed` change cannot be judged and is reported. 0.13.0 carried neither, where 0.12's `field_value` events carried both. `listen-fire upgrade`'s note on `organization.updated` now offers ``AND c.`Field Change` == null`` to hear the record's own updates alone.

### Deprecated

- **The loop guard slot is retired.** A project whose `lf.yaml` names one (`core: { loopGuard: … }`) runs as before, but listen-fire starts no guard: it prints one notice naming it as it starts, and never calls `guard.open` or `guard.recordWrite`. It also no longer reads each record back after a write to hand it to the guard, which saves one `readRecord` call per write. listen-fire's loop breaker (`loopWindow`, `loopDepth`) already caps every chain of writes and arrivals, and nothing read what a guard remembered. Remove `core.loopGuard` from `lf.yaml`; 0.14.0 refuses it.

- **`triggerEventOf`** in the engine package's `public/inbound` is deprecated. It builds the 0.12 trigger, which no 0.13 host makes; build a run's event with `arrivalTriggerOf`. 0.14.0 removes it.

### Removed

- **The loop guard slot's `guard.isEcho` is retired** (within adapter protocol 2; no version moves). listen-fire stopped calling it in 0.13, when the loop breaker replaced echo suppression. Now listen-fire's built-in guard, `@lf/fingerprint-guard`, no longer answers it (`listen-fire --contract-guard` refuses it as `method_not_implemented`), and the slot's contract suite holds a guard to `guard.recordWrite` alone. A guard module that still offers `guard.isEcho` loads as before and is never asked.

### Fixed

- **A function over one of several payload nodes runs.** `function settled(e: <Payment | Refund>)`, fired by `listen to hooks-[:Requests]-><Payment> fire settled`, takes the stated Payment, as TypeScript's `Payment | Refund` takes a Payment. Before, the check refused it as naming another connection, and a run of it failed (`MOVENG_UNSUPPORTED`) wherever the check did not see the function's type.
  - The stated node must fit some member (`MOV_LISTEN_PARAM_MISMATCH` otherwise), and every member is a declared node: the run holds the payload as a value, so a record member is refused where the listen names the function.

- A listen that could not judge an arrival keeps, with that fact, what landed (as its module reported it) and the module it came from. `@lf/system` now knows a report about one of its own `Arrival Not Judged` events by that landing's `Kind` on its own `Events`, where before it matched a prefix of the record id it minted. The store slot's `unjudged.note` and `unjudged.list` carry `adapter` and `landing`; `@lf/postgres-store`'s migration 17 and the SQLite state file add both columns, and a fact kept before has neither. A host other than listen-fire must keep the landing too ([platform-adoption-0.13.md](docs/contracts/platform-adoption-0.13.md)). The `Event` record programs read is unchanged.
- `movement-lang`'s shared comparison unit, which modules filter with, reads a date as the engine does: only an ISO 8601 text is a date, and one with no offset is UTC. Before, it read a text with no offset in the machine's own time zone, and read texts such as `Mar 5, 2024` as dates where the engine orders them as text, so a module could keep or drop a record the engine would have judged the other way. It is now held to the same comparison table as the engine (`engine-contracts/conformance/taken-comparisons.json`).

- **An email's record no longer carries Mailgun's signing fields.** `@lf/email` merged the whole inbound form into the email's fields, so Mailgun's `token`, `timestamp` and `signature` reached every run, every write made from the record, and the delivery's kept arrivals. The record now holds only the email's own fields, the module declares them in `inbound.redactFields` so a kept request drops them from its body too, and the other modules with inbound webhooks were checked for the same pattern (none copies signing material into a record).

- **The edges off a fired Dealroom or Evertrace record answer again.** A run fired by a Dealroom round read nothing through its `Company` or `Investors`, and one fired by an Evertrace list entry or signal nothing through `Signal`, `Experiences` or `Educations`: the polled record's landing held only its named fields, and those edges read the record as the provider sent it. The landing now carries both.

- **A run a listen fires reads who caused it as its actor again.** In 0.13.0, `@actor_email`, `@actor_name` and `@actor_id` were empty, and no acting user was resolved from the sender, for every run fired by a Granola meeting, an email, a Slack message, reaction or button press, a Telegram or WhatsApp message, or an Attio change. The modules read the actor from the 0.12 event's payload, which a 0.13 run is never handed; they read it from the record that arrived now. `module-kit`'s `firedRecordFields(event)` reads that record's fields for any module. An Attio change keeps Attio's `actor` beside its named fields for this.

- **A webhook delivery's acknowledgement counts what it brought.** `eventsProcessed` counts the arrivals (and any events) a delivery reported, on `listen-fire` and in the engine's door; since 0.13 it was always 0, as modules report arrivals, not events. Only a sender that reads the count noticed.
- **`@lf/webhook` keeps no token a sender puts in the query or the body.** It declares `inbound.redactFields`, so the request a delivery keeps for a replay drops the query parameters and top-level body fields `token`, `access_token`, `api_key`, `apikey`, `api_token`, `secret`, `client_secret`, `password` and `signature`. The run still reads the body as it was sent; a replay reads it without them.
- **A Slack reaction on a file arrives again.** It arrives on the `Reactions` of each message that shares the file, as a reaction on that message does (`@lf/slack` reads the shares with `files.info`); since 0.13 it was dropped. When Slack does not answer `files.info`, the delivery fails by name and Slack sends it again.
- **An Airtable change names the fields it touched and its ids again.** A table's change carries `Changed Fields` (every field a created row was given, none for a deleted one) and `Base Id`, `Table Id` and `Record Id`, as 0.12's `Record Change` carried `Changed Fields`, `base`, `table` and `record`. 0.13 dropped them with the type, though nothing else gives a deleted row's id or the list of fields an edit touched. The migration guide says how a 0.12 function's reads become these.
- **An Affinity list entry's change is never dropped without a word.** A column of an opportunity list now finds its list (the module searched only the organizations' and people's field catalogs). A change whose list still cannot be named arrives stating no record type, so each listen on `Changes` it could be for reports an `Arrival Not Judged`, and `listen-fire listens replay` puts it through once the list is known. Since 0.13 it ran nothing and said nothing. A listen on another record type's `Changes` whose filter the change could pass reports it too, since the host cannot tell it is not its own.
- **An Affinity opportunity list's columns are its entries' fields.** `List Entry — <opportunity list>` reads its list's own columns (read-only), and its change's `Field` names them, so ``c.Field == "Deal Stage"`` matches; since 0.13 its arrivals never set `Field`, and such a filter checked clean and never ran. The list's change `Field` stays text within 0.13, as 0.13.0 typed it.
- **An Affinity field the record type does not name is unknown on its change.** A field value's change whose field the record type does not name (one the connection cannot see, or one made since) marks `Field` unknown, so a listen filtering on it reports an `Arrival Not Judged`; since 0.13 `Field` was left off, and `c.Field == null` ran on it as if it were the record's own update.

## [0.13.0] - 2026-11-02

A new compatibility key: waiting and listening become traversals, and callbacks retire.

- **What changed.** An answer from outside arrives on an edge its module declares `listenable`: a press on a message's `Interactions`, a form's answer on its `Submissions`, a reply on a thread's `Replies`. A run waits for one with `await x-[:E]->`, or `await new x-[:E]->` for one that arrives from now. `callback(…)` is retired for buttons on a message and forms from the new `@lf/forms`; `await first(x)` is written `await x`; a wait's `WHERE` keeps the values it read from the run.
  - A listen is a traversal ending on such an edge, `listen to gh-[n:Notifications WHERE n.Reason == "mention"]-> fire triage`, and the settings form `listen to gh { events: [...] }` is retired for it (`MOV_LISTEN_SETTINGS_RETIRED`). Each listen's filters are judged one way on every host, listens on one edge share one poll or webhook, and the host breaks loops itself, so `suppress_self` goes.
  - A field is never read through a value that may be missing (`MOV_ABSENT_REQUIRED`): test it with `exists` first.
- **Why.** A callback was a second way for a run to wait, outside the graph, with its own ids, URLs and host machinery, and a settings listen was a second vocabulary per module, unchecked against what arrives. As edges, answers and events get what every traversal gets: typed fields, a checked `WHERE`, and the checker's diagnostics.
- **Which pins it reads.** `0.13.x` only. A project or an automation pinned to `0.12.x` is refused by name ("validate it under 0.13.0 and upgrade it"). A change that alters what a construct means says so in its own entry below and in a checker diagnostic under a `0.13` pin.
- **To upgrade.** Replace each `callback(…)` by hand (`MOV_CALLBACK_RETIRED` names the replacement). Then run `listen-fire upgrade`: it respells `await first(…)` and each settings listen whose module says how (a fix that changes what a listen hears only under `--all`), lists each wait whose `WHERE` now captures a value, and moves the pin to `0.13.0` once every file checks clean. Let runs parked under 0.12 finish first: a 0.13 engine cannot resume them. The guide is [docs/language/migrating-to-0.13.md](docs/language/migrating-to-0.13.md).
- **For lf-platform, store modules and embedders.** Adapter protocol 2.6, the store slot's new and reshaped methods, and the host and module changes are collected in one list: [docs/contracts/platform-adoption-0.13.md](docs/contracts/platform-adoption-0.13.md).
- **Known gaps.** Two reads are not refused yet: a field read off a graph record that may be missing (`x = only(…)`, then `x.Name`), and an index read of a held value that may be missing (`l[1].Stage`). Optional chaining (`?.`) is not in 0.13; a later release adds it with both refusals. Deferred past 0.13 as well: retiring the loop guard slot (0.13 never asks it, see below); recognising an `Arrival Not Judged` by its landing's `Kind`, where 0.13 recognises the id the system module minted; letting a run's walk read an earlier hop's alias and a listen hop onto a union, which 0.13 refuses (`MOV_HOP_READS_EARLIER_HOP`, `MOV_LISTEN_UNION_HOP`).

### Changed

- **Breaking: a field is never read through a value that may be absent**, as TypeScript's strict null checks refuse `x.F` where `x` may be undefined. A change's row before and after (`c.Previous` is absent on a created row, `c.Current` on a deleted one), a name bound to one (`r = c.Previous`) and a map member that may be absent (`d.a`) are refused where a field is read through them (`MOV_ABSENT_REQUIRED`), in a function and in a listen's or a hop's `WHERE`. In 0.12 the read answered absent and checked clean, so `c.Current.Stage == "Interview" AND c.Previous.Stage != "Interview"` read through an absent row unseen. The way around it is to test the value first:
  - `exists(c.Previous) AND c.Previous.Stage == "Applied"`: `exists(x)` proves `x` present in the right side of `AND` (`&&` in a function);
  - `NOT exists(c.Previous) OR c.Previous.Stage != "Interview"`: `NOT exists(x)` proves it present in the right side of `OR` (`!` and `||`);
  - `if (exists(c.Previous)) { … }`, and `exists(x) ? … : …`, as `x != null` always narrowed.
  - The test goes through parentheses, and no further than the operand it guards. `?.` is not added in 0.13.
  - `exists(…)` takes a value again (`exists(r)`, `exists(c.Previous)`, `exists(c.Current.Stage)`): the same test as `!= null`. In 0.12 it took a walk only.
  - A graph record that may be absent (`only(…)`, `first(…)`, a named `match`) is unchanged: `x.F` off it still reads absent.
  - The judge reads an operand of `AND` or `OR` only when the operands before it leave the answer open (it read every leaf of a conjunct first), so a read the test guards is never read on an absent row: an `unknown` field the guarded side reads no longer makes the arrival undecided. `AND`, `OR` and `NOT` are three-valued: an `OR` one side holds holds, and an `AND` one side fails fails, whichever side that is and whatever the other could not read; only what no side decides is undecided. `listen-arrivals.json` gains the cases.
  - `listen-fire upgrade` writes the tested forms for Airtable's `field` and `becomes` (above).
- `cron`, `manual`, `@lf/email` and `@lf/webhook` are listened to as edges (`listen-fire upgrade` rewrites each 0.12 listen):
  - `cron-[t:Ticks WHERE t.Schedule == "0 9 * * 1-5" AND t.Zone == "Europe/London"]->`: a tick per occurrence of each schedule and zone named (`==`, `IN`, or an `OR` of `==`). A listen naming no zone ticks in UTC. Two listens on one schedule and zone share one clock: the cron unit's `Ticks` is a polled edge (`pollEverySeconds: 60`, overridden per connection by `pollEvery: { cron: … }` in lf.yaml), and its ticks are its shared poll's `poll_edge` rows. `listen-fire drain --kinds cron` is refused by name: name `poll_edge`.
    - Each poll fires every occurrence since the last one: a minutely schedule polled every five minutes fires five ticks a poll. Occurrences older than one poll interval were missed while nothing polled; of those only the latest fires, once.
    - A tick fires up to one poll interval late (60 seconds by default), where it fired within a second in 0.12.
    - One listen fires once per instant, however many spellings of a schedule or zone it names (`IN ["0 9 * * 1-5", "0 9 * * MON-FRI"]`).
    - A zone is read as the checker reads it, offsets (`+01:00`) included. A schedule or zone the clock cannot read fires nothing and prints a line each poll naming it; the others the listen names still fire.
    - The first upgrade from 0.12 skips one catch-up: 0.12's per-listen cron checkpoints are not carried to the shared poll, whose first poll only arms. An occurrence missed while the upgrade ran does not fire.
  - `manual-[:Invocations]->`: `listen-fire run <movement>` is an arrival on it, to the listens that fire the movement.
  - `inbox-[e:Emails WHERE e.Key == "deals"]->`: each message arrives on `Emails` with the plus-suffix it was sent to as its `Key`, lowercased. A listen names the keys it takes; mail no listen names runs nothing, and a line says so with its key. Mail sent to the box itself has the empty key: `inbox-[e:Emails WHERE e.Key == ""]->` hears it. A key may hold any character an address's plus-suffix can (`deals_q3`, `q3.deals`), lowercase. A plus-suffix with a non-ASCII character (an internationalised address) matched in 0.12 and has no spelling in 0.13: `InboxKey` is ASCII.
    - The upgrade rewrites a 0.12 listen with no key to `e.Key == ""`, and a key written in capitals lowercased (`{ key: "Deals" }` becomes `e.Key == "deals"`), as 0.12 compared keys without case.
  - `hooks-[:Requests]-><Payment>`: each delivery arrives on `Requests`, its body untyped JSON, and the listen states the node it is. A delivery that fits no stated node is answered 400, naming the fields, and runs nothing; one that fits another listen's node runs only that listen.
- `@lf/github` is listened to on its `Notifications` edge, polled every minute (`pollEvery` in lf.yaml overrides it for a connection): `gh-[n:Notifications WHERE n.Reason IN ["mention", "assign"]]->`. A 0.12 `{ events, participating }` becomes `n.Reason IN [...]` and `n.Participating == true` (`listen-fire upgrade`); `participating: false`, which heard every thread, becomes no comparison. Listens on one connection with the same `WHERE` share one poll. A reason GitHub never sends is a warning where it is written (`MOV_ENUM_UNKNOWN_VALUE`), where a 0.12 `events` value was an error.
- `listen-fire run --event` takes an event file of arrivals (`{ "external": "cron", "event": { "arrivals": [ … ] } }`), judged against the traversal listens on their edges as a delivery is. One arrival runs a listen once, however often it is handed over. `--dry-run` refuses such a file.
- A listen's `WHERE` reads an arrival's fields by the names the program writes, as its run does, also where a module keys its records by its own field ids: `inbox-[e:Emails WHERE e.Subject CONTAINS "Series A"]->` fires. Before, an email listen reading any field but `Key` never fired, and nothing said so. A catalog position carries `fieldIds` (name to id, where the two differ), and each host reads every record an arrival carries by those names before judging it (`conformance/listen-field-names.json`). An email's arrival carries its derived `Body` too.
- A module that applies the taken part of a listen's `WHERE` itself (`takenApplied`) decides each comparison as the judge does: module-kit's `holds` orders numeric texts as numbers, reads only ISO texts as dates (UTC when they name no offset), compares lists as sets and reads `== null` as absence (`conformance/taken-comparisons.json`, run by the engine and by module-kit). Before, it could drop an arrival the judge would fire (`"100" > "20"`).
- `@listen-fire/embed`'s `dispatch` answers `{ runs, notJudged }`: each arrival a listen could not judge, with the listen's pipeline, the arrival, the reason and the delivery, as `listen-fire` keeps `Arrival Not Judged`. It refuses a delivery it cannot route, naming why (a module it lacks, a connection the tenant does not hold, an arrival that does not parse, a keyless arrival off a record), and clears the waits of a run that ends in its first segment, as `listen-fire` does.
- In a Rust embedding, `embed::listens(source, &catalog, version)` answers each listen's plan, and `Listen::judge(&arrival, now_ms)` decides an arrival as `listen-fire` does: a listen is no longer routed by its edge alone, its `WHERE` ignored.
- `listen-fire upgrade` applies as safe only a rewrite that hears what the 0.12 listen heard. A module's mapping says where its rewrite hears otherwise (`changed`: a note, and the rewrite applied only under `--all`), where its events also arrive on other edges (`alsoArrivesOn`: no rewrite, one listen per edge), and a value that narrowed nothing (`null`: no comparison). Affinity's `*.updated`, Slack's `message` and `app_mention`, GitHub's `participating: false` and gmail's `label_added` are corrected (each below). A field whose meaning its module changed (`changedIn` on its descriptor, `changedFields` on the catalog's position) warns wherever a program reads it, on a check for the upgrade from before that release (`MOV_FIELD_MEANING_CHANGED`, a warning that does not hold the pin): gmail's `Labels`. Why: these rewrites were marked safe while hearing more or less than 0.12 did, so an upgraded listen changed without a word.
- An owned scalar's literals are validated by the format its module declares (`owned.format`: `cron` or `timeZone`), never by the scalar's name. Why: a scalar was checked as a schedule or a zone because of what it was called.
- A listen added or edited later on a polled edge that has no cursor arms on its first poll: what is there is kept as seen, and only what arrives after fires it. Before, it fired the backlog. A poll that brings nothing new keeps no delivery and says nothing, and a poll's "has run the arrival … before" lines print only under `LF_LOG=debug`.
- A shared poll keeps what no listen could judge (`Arrival Not Judged`) in the same write that moves its cursor (the store slot's `inbound.keepDelivery` takes `unjudged`). Why: a crash between the two writes lost the fact.
- A webhook registration that fails is tried again on `listen-fire serve`'s tick, waiting from 30 seconds doubling to an hour, where it was tried again only at the next edit. A webhook no listen needs is removed rather than renewed, and a delivery to one says so once.
- The judge of an arrival compares an owned field the arrival carries (a tick's `Schedule`, a message's `Key`) as the text it is; it is undecided only on one the arrival does not carry.
- An arrival may name the fields its module could not read (`unknown` on its landing and on each parent, adapter protocol 2.6). A listen whose filter reads one is undecided and runs nothing, where before the field read as absent, compared false and skipped the arrival silently; every other listen on the arrival is judged as usual. `@lf/slack` names a message's `Mentions App` unknown when Slack cannot say who the app's bot user is (`auth.test`), and a carried channel's `Name` when it cannot read the channel (`conversations.info`), where it set `Mentions App` to null and dropped the channel. The delivery is acknowledged either way: listen-fire never relies on a provider sending it again. `listen-arrivals.json` gains the cases; `PlanArrival`'s records take `unknown` (`listenFires` passes it through).
- An arrival fires a listen only when what landed, and each record it carries for an earlier hop, is of the record type the listen's hop lands on. Before, a listen was matched by its last edge's name alone: one edge name hangs off several record types (every `@lf/stripe` object's `Changes`), so `listen to pay-[:Customers]->-[c:Changes WHERE c.Kind == "created"]-> fire welcome` also fired on an invoice's `invoice.created`, its `CustomerChange` parameter bound to an invoice's change.
  - A record of another type skips the listen. An arrival whose landing or carried parent states no `recordType` runs no listen, and the host says why: a module states each one's record type as it describes it (adapter protocol 2.6). Every bundled module, `cron` and `manual` already did.
  - A module whose one listenable edge name lands on the same record type from two record types is refused when `listen-fire` describes it, naming the edge: its arrivals could not be told apart.
  - The judge's input (`judge_arrival` in the wasm, `PlanArrival` in `engine-contracts`) takes each record as `{ recordType?, fields }` where it took the fields alone; `listen-arrivals.json` gains the cases.
  - A skip because of record type says so: the judge's verdict is `{ skips: n, reason }`, where it was `{ skips: n }` for every skip, and `listen-fire`'s debug line gives the reason rather than "does not match the WHERE". A skip by a `WHERE` is `{ skips: n }` as before.
  - A wait is keyed by record type too, where a module needs it. `awaitKeys` is told each head's `recordType` (adapter protocol 2.6; `AwaitHead.recordType`, optional), and `@lf/affinity` keys a record's `Changes` by its kind and id, in its answer and its arrivals alike (`organization:13`). Why: Affinity numbers organizations, persons, opportunities and list entries apart, so a wait on organization 13's `Changes` was answered by person 13's change. Stripe's ids carry their object's prefix and Attio's are UUIDs, so their keys are unchanged.
  - A delivery is no longer refused for misfitting the stated node of a listen on another record type's edge of the same name: that listen skips it.
- An arrival every listen on its edge skips by its `WHERE` prints one line on an edge whose module declares `addressed` (email: mail goes to a key its sender chose), and under `LF_LOG=debug` on any other; the line gives its values of the owned fields those `WHERE`s compare (`email: the arrival … on Emails (its Key is "deal") matches the WHERE of no listen on it: it runs nothing`). A delivery that fits a listen's stated node prints nothing of the listens whose node it does not fit; one that fits none still names each.
- `listen-fire run <movement>` says when an invocation does not match a listen's `WHERE`, and `--dry-run` rehearses only the listens it matches.
- `listen-fire` refuses to serve a project that fails `listen-fire check`: any check error, not a warning, stops `serve` (with `--doors-only` too), `drain`, `run --webhook` and `resume` with no run id.
  - The refusal prints each error as `listen-fire check` does (file, line, column, code and message), then a line saying to run `listen-fire check`.
  - Under a running `serve` or `drain`, an edit that leaves any check error is refused and the running files keep serving. Before, an edit was refused only when it raised a file's count of errors, so a project that already had errors went on serving them.
  - `run --event`, `run --poll` and `listens replay` route arrivals to listens, so they refuse such a project too. `run <function>`, `runs rerun` and `resume <run>` still open it (a run of a function in a file that does not check is refused by the engine, as before).
  - Why: a project served in part routes some deliveries and silently drops others; a refusal at the start says which files to fix.
- A module declares what each edge offers for listening with `listenable: true` on the reference, in place of `awaitable` and `watchable`.
  - Every module set the two retired keys together.
  - `readable` still says whether the edge can be listed, so an edge may be listenable, listable, or both.
  - Three optional keys describe arrivals: `identity` (the field of what lands that names an arrival), `version` (the field that changes when an arrival changes) and `cursor` (whether the module can list arrivals since a mark it hands out).
  - `identity` and `version` must name a field the landing's type declares, or `listen-fire` refuses the module, naming the field and what the landing declares.
  - `@lf/slack`'s `Replies` declares `listenable` and no `identity`: a reply's record id (its channel and `ts`) names it, listed or announced.
  - A module that still declares `awaitable` or `watchable` on a reference is refused when `listen-fire` describes it, naming `listenable`.
  - `resolvesEmpty` is retired too: a deleted record leaves the wait waiting on every edge, so a module has nothing to declare. A reference that declares it is refused when `listen-fire` describes the module, saying so; `@lf/slack`, the example CRM and the catalog snapshot no longer carry it, and the story analysis's awaited traversal no longer reports it.
  - The catalog snapshot contract moves to version 2, since a member was removed. Version 1 is still read, and deprecated. A snapshot of either version that still carries `awaitable`, `watchable` or `resolvesEmpty` is refused by both readers.
  - Why: an edge's two capabilities, being listed and announcing arrivals, are separate facts, and the two retired keys only ever said the second one twice.
- The story analysis moves to version 2: its awaited traversal says `listenable` where it said `awaitable`, the catalog's word since 0.13.0, and a renamed member bumps the version. A listen on a traversal carries its `path` (docs/contracts/story-analysis.md). Version 1 is still read, its `awaitable` read as `listenable`, and deprecated.
- `await x-[:E]->` waits for one record on an edge its module announces arrivals on (`listenable`), and `await new x-[:E]->` waits only for one that arrives after `x` entered the run.
  - A run started by a delivery reached its trigger, and each record its trigger's arrival carries (an Attio change carries its deal), at that delivery. So `await new` on one of them counts from the delivery: a second change of the deal in the same delivery answers `await new d-[:Changes]->`, and the change that started the run never does. A record the run walks to that its arrival did not carry (the deal's company) counts from the walk. Why: the run has reached its triggering event before it starts, and a delivery's other items about the same record are part of what happened.
  - A plain `await` takes the first match already on the edge, in the edge's declared order, or else the first to arrive. On an edge that can be listed but declares no order, it is refused (`MOV_AWAIT_UNORDERED`): write `await new`.
  - `await first(…)` is retired: `MOV_V5_SPELLING` respells it `await <traversal>`, a safe fix `listen-fire upgrade` applies. It waits for the same one record.
  - Awaiting an edge that announces nothing (`MOV_AWAIT_NOT_AWAITABLE`) suggests a read, or an `await until(…)` on the condition.
  - Awaiting a walk of more than one edge is refused (`MOV_AWAIT_BARE_WALK`): bind the record the last edge leaves from, then await that edge off it.
  - Reading an edge that can only announce, outside a wait, is refused as before (`MOV_AWAIT_REQUIRED`); its message now shows the wait to write.
  - A name called `new` is still a root: `await new-[:Notes]->` waits on the record `new` holds.
  - Why: a wait is one record off a listenable edge, so the bare traversal says it; `first(…)` said it twice.
- The handbook teaches waiting as traversal. Its reviews chapter covers waiting on a person, `await` and `await new`, buttons, form links (`host-links`), a deleted record ending a wait, and captured values; every wait it shows on a person or a system, in a chapter or a module's section, sits in a `race` with a `sleep`, and its tests hold that. The Slack, Telegram and WhatsApp module sections write their waits as `await x-[:E]->`. A chapter that teaches `callback(…)` or `await first(…)` breaks the handbook's prose contract. `MOV_CALLBACK_RETIRED`, `MOV_AWAIT_UNORDERED` and `MOV_AWAIT_VALUE_CAPTURED` end with a pointer to the reviews section that shows the fix (`reviews#waiting-on-a-person`, `reviews#await-and-await-new`, `reviews#captured-values`).
- A wait's `WHERE` reads a field of a record from the run (`founder.Email` in `await m-[x:Replies WHERE x.From == founder.Email]->`) once, when the wait is reached. Under a 0.12 pin it was read again at every check, so a change to that record while the run waited changed what the wait accepted.
  - What the `WHERE` reads from a system, such as a walk off a connection, is still read at every check.
  - `listen-fire upgrade` from a 0.12 pin lists each such wait as a warning (`MOV_AWAIT_VALUE_CAPTURED`), naming the fields read.
  - There is nothing to rewrite, so the warning does not hold the pin: the pin still moves to `0.13.0`.
  - A wait that should follow the live value tests it after the wait, against `refresh(founder)`.
  - Why: a wait keeps the values it was written with, as a closure keeps what it closed over; it does not fetch them again while it waits.
- An `await` on a module's edge is answered by `listen-fire`'s own log of what arrived, not by asking the module.
  - The run opens the wait when the awaited record enters it: just before the write that makes it, as it is read, at a block's head, or as a function's or a closure's parameter (marked before the call reads its arguments, or a `map` its members). An answer that lands while the write or the read is still running counts. A `map` member that starts only after the run parked and resumed waits from the mark the `map` took before it first read its members.
  - A plain `await` on an edge that can be listed takes the first match the listing holds; else, and for `await new`, the first arrival since the record entered that its `WHERE` takes. Two arrivals in one wake resume the run once, binding the first. Two plain `await`s on one record's edge share its wait, and both take the listing's first match.
  - An arrival that names its record is bound as that record, as the listing would have bound it, so a walk, a write or another `await` off it works however it came.
  - A record deleted while a run waits on it leaves the wait waiting; race every wait on a person or a system with a `sleep`.
    - A wait whose record is deleted never resolves, on every module: many systems cannot say a record went, so none is relied on to. What follows the `await` never runs, and the run stays parked. A `race` arm on such a wait never settles, as a promise that never resolves loses a race, so a `sleep` beside it takes the race.
    - The same holds when the record is deleted before the wait opens, and in an `all` arm or a `map` member, whose combinator or op then never finishes.
    - Store modules: a gone arrival wakes no wait. `waits.log` answers no wait for it, and `parks.commitSegment` queues no wake for a wait whose record is gone (docs/contracts/store-slot.md).
    - The wait is marked stranded, and `listen-fire runs` shows it (below, under Added). A record already gone when its wait would open gets a wait all the same, opened without a key, so the run parks on it and is shown stranded the same way.
    - Why: before, the wait settled empty and the code after it was skipped, which only modules that report deletion could do; a program then behaved one way on one module and another way on the next.
  - So what an `await` binds is never absent where it is read: the check types it present, and a walk off it needs no `if (x == null)` guard. Before, such an edge's `await` was typed maybe absent, and an unguarded walk was refused (`MOV_ABSENT_REQUIRED`) though the guard could never run.
  - What a function that awaits a record answers a combinator, a collection op or its caller is what it returns: an `all` slot, a `map` member and a call's result are typed present, as for a function that does not wait.
  - A run started by a delivery waits on its trigger record from the delivery's mark, so what arrived while the run was starting counts, and the delivery's own arrivals never answer it.
  - An await that loses a `race` to a `sleep` wakes nothing when its answer comes later.
  - Each stretch of a run between two parks keeps its progress in one write when it parks or ends: where it parked, what its `all`, `race` and `map` wait on, the end of the wait it resumed, and whether the run is now parked, completed or failed. A run whose worker dies before that write has moved nowhere: the wake is tried again, resumes the same leaf, and runs on as though nothing happened. An arrival a resumed run took is kept as taken in that same write, so a run that dies first reads the arrival again. A run that has lost its lease to another worker takes no arrival.
    - A resume that goes another way on its retry than it did before its worker died (an adapter read answers differently, so a branch that finished the first time parks the second) fails the run: `the run's replay diverged from its first attempt at <address>…`. Before, such a run stayed parked forever.
    - A `race` arm that wins after the run parked leaves the race to its run to settle, owed in that same write as a `settle_race` work row. The step that settles the race, and runs the code after it, deletes the row in its own write, and a run is never completed while it owes a race. Why: before, the race was owed only in the worker's memory. A worker that died between the arm's write and the race's settling left the run parked with nothing to wake it, or let a later arm complete the run without the code after the race having run. And when every arm resumed at once, the last arm's write completed the run before that code ran. `listen-fire drain --kinds` takes `settle_race`.
    - Store modules: a new method, `parks.commitSegment`, keeps that stretch's joins, its parks, the end of the leaf it resumed, the run's settle (as `runs.settle` takes it), the races it owes (`owedRaces`) and the race it settled (`settledRace`) in one fenced write, and in that write queues a wake for each wait it parks whose arrivals are unread. listen-fire calls it at the end of every stretch that parked, recorded a join, resumed a leaf or settled a race. Of the other stretches, one that settles its run does so with `runs.settle` alone, and one that leaves its run as it stands writes nothing (a failed stretch of a run already settled). listen-fire fails the run when a store module does not answer `parks.commitSegment`. A new read, `parks.owedRaces`, lists the races a run owes, which listen-fire reads as each stretch ends; `joins.deleteFrames` and `leases.dropRunState` drop them with their frame and their run. `waits.note` may name the `leaf` it was made under, which `parks.finishLeaf`, `parks.commit` and `parks.commitSegment` keep and `parks.claimLeaf` drops; `waits.note` may carry the run's lease (`fence`), and is refused (`run_lease_lost`) when it is lost (docs/contracts/store-slot.md).
  - A resumed `all` arm or fan-out iteration whose `match` finds nothing now settles null (the arm) or is skipped (the iteration), as it is on first reach. Before, it ended the whole movement.
  - `listen-fire run --dry-run` opens no wait, and its `await` binds an empty landing.
  - A run parked under 0.12 is refused on resume: `this run parked under listen-fire 0.12 (park state 2); a 0.13 engine resumes park state 3`. The park state contract moves to version 3: a record parks with its waits, and an await with the values its `WHERE` captured.
  - Embedders: the host families contract moves to version 2. A new optional family, `park.waits` (`mark`, `open`, `arrivals`, `note`), serves the waits; `park.sink.commitAwaitPark` and `park.wake` name the wait (`waitId`). A Rust embedding's `Store` gains the six wait methods, and `RunInput.trigger_mark`. See `docs/contracts/host-families.md` and `docs/embedding.md`.
  - The `wake` door refuses `{ keys }` (400, naming adapter protocol 2.5 and `arrivals`): a module reports what arrived instead. `resolveAwait` and `wakeKeys` are no longer called for a wait.
  - The acme example's CRM lists a company's comments oldest first, announces approvals on a company (`Approvals`, which only announces), and reports a deleted company's edges as gone.
  - Why: the module only reports what happened; `listen-fire` keeps what each run has waited for since its record entered, so an answer is never lost between a write and the wait that reads it.

- `@listen-fire/embed` (what `lf-platform` and SaaS embedders build on) fires a listen by the check's plan of it, as listen-fire does: an embedder hands its tenant's arrivals to `dispatch(tenant, { adapterType, connection?, arrivals })`, where it handed an event (`{ … event }`). Why: the listen is a traversal in 0.13, and the arrival that lands on its last edge is what fires it; both hosts now decide every arrival with the engine's one judge.
  - `SavedProgram.listens` holds the plan of each listen (`ListenPlan[]`), replacing `listeners`. A saved program the 0.12 way has none, and neither does one pinned to 0.12: it runs nothing, the host says so naming the program and the remedy (save it again), and the tenant's other programs still run.
  - Each arrival runs every saved listen on its module and last edge that hears its connection and whose judge says it fires. An arrival whose `notFor` is a listen's pipeline skips that listen. One the judge cannot decide runs nothing; the host says why, once per delivery, through the new `log` option.
  - `run(tenant, { program, text })` lands an Invocation on the manual unit's `Invocations` (`listen to manual-[:Invocations]-> fire f`), its `Text` the text given.
  - A save refuses, by name, a listen this host would not fire as written: one in the retired settings form (its 0.13 warning becomes the refusal); one whose earlier hop has a WHERE the module's arrivals do not carry the record for, which only listen-fire lists members to judge. Each would otherwise be saved and never fire, or fire on what it should not.
  - A listen that states the node its landing is (`listen to stripe-[:Requests]-><Payment> fire paid`) runs only on an arrival whose fields fit the node, as on listen-fire. One that fits no listen on its edge runs nothing, and the host says what does not fit, one line per listen, through `log`.
  - A delivery is one `dispatch` and one store write, as listen-fire keeps it: its arrivals logged, a work row for each run it starts, and a wait opened for each such run, on its trigger and on each record its trigger's arrival carries, from the mark before them, so a later item of the same delivery answers a run's `await new` and the trigger never answers its own; then the call starts each run from its row, and the runs its arrivals woke step on. `arrive` is gone: hand each delivery to `dispatch` alone. Why: two calls diverged from listen-fire in either order, and a forgotten `arrive` left awaiting runs asleep.
  - A run the call does not start (a store write failed, or the process died) is not lost: its row stays, and `tick` starts it once a run lease has passed. `dispatch` then throws, naming each run; a delivery with an `id` has the id forgotten, so the provider's retry is kept again, and still runs each arrival once. Why: the runs started after the write, and a failure there lost them, a retry under the same id being refused as kept before.
  - A listen runs an arrival once: its receipt (`arrivalReceiptKey`, listen-fire's `arrival_receipt_key`) is taken in the write that starts its run, so a redelivered arrival runs nothing. A delivery's `id` (the provider's) keeps a second delivery under it out whole.
  - The store's `runHost` serves `keepDelivery`, `completeKey` and `forgetDeliveryId` (`DeliveryRowStore`, which gains `forgetDeliveryId`) and `startArrivalRun` (the new `ArrivalRunStore`, taking the run row's fields and its team), as `memoryRunHostStore` does; a store of your own adds them. Over the store slot, the team is `events.startRun`'s new `teamId`.
  - A listen the save would refuse runs nothing when a store holds it all the same (an authoring tool's save), said on each delivery from its module; a listen whose stated landing cannot be read runs nothing alone.
  - Each saved program is read once by its content (its parse, its listens' pipelines, the node each states its landing is), not per delivery or arrival.
  - What the embedded host still does not do: there is no loop breaker (a listen whose run writes what it listens to fires on its own write), and a listen whose earlier hop only listen-fire lists members for is refused, not re-resolved.
  - `@listen-fire/authoring-mcp`: a save hands its host `listens` (the plans, against the tenant's catalog), replacing `listeners`; `runnable` is a listen on the manual unit; a save whose traversal listens do not all check warns how many will not fire.

### Added

- A module's field may hold a record (`kind: "record"`, `record: { typeId }`): a value, not a reference, like a change's row before and after (`Current`, `Previous`). It reaches the catalog as the `record` field type with its position named (`{ "kind": "record", "position": { "kind": "position", "position": "Candidates" } }`: the checker's position reference, its instance the schema's own), and a field any record may lack says `mayBeAbsent` (`{ "kind": "maybeAbsent", "of": … }`). A dot read goes on through it as the record it is: `c.Current.Stage` is checked against that record's fields (`c.Current.Stge` is `MOV_UNKNOWN_PROPERTY`, naming them) and typed as its field, maybe absent where the record may be. It reads the same in a listen's `WHERE`, judged on both hosts from what the arrival carries, and in a body. `MOV_READ_THROUGH_FIELD` still refuses reading on past any other field, and an edge stays an edge: reading through it would hide a fetch. What such a field holds has its own type, TypeScript's plain object type: its fields, typed, and nothing else. It reads the same bound to a name (`r = c.Current`, then `r.Stage`), and where it may be absent the name may be too (`r.Score + 1` asks for a guard). It has no edges and no identity, so it is never walked off (`c.Current-[:X]->`, `r-[:X]->` and a block headed `r-[:X]->` are `MOV_WALK_OFF_HELD_RECORD`, pointing at the live record: `c-[:Record]->-[:X]->`), never written (`write r { … }` is `MOV_WRITE_POSITION_NOT_RECORD`), and never passed where a record is asked for (`g(c.Current)` into `<at-[:Candidates]->>` is `MOV_CALL_ARG_TYPE`); an edge's name read off it (`c.Current.Role`) points at the live record too. Its live record is an edge the module declares. Why: a change carries its row as it was and as it is, and a listen compares them (`c.Current.Stage == "Interview" AND c.Previous.Stage != "Interview"`) without a fetch, which a listen's `WHERE` may not make. Describe refuses a `record` field naming no type, in the same words in `listen-fire` and an embedder's describe. `listen-arrivals.json` gains the cases.
- A narrowed record is accepted where the type it narrows is asked for. Assignability follows the narrowing walk that made the record, not its fields one by one, so it is not TypeScript's structural assignability: a function typed by every table's changes (`<hiring-[:Change]->>`) takes what a listen narrowed to one table fires (`Candidates Change`), and a table a WHERE selected passes where a `Table` is asked for. The narrowing is the record's derivation, followed hop by hop: an edge off a narrowed record lands on what narrows the same edge's landing off the type it narrows (the changes of one table narrow every table's changes; the live row of one of them narrows any row). Never the other way: a change of any table is still refused where one table's is asked for (`MOV_LISTEN_PARAM_MISMATCH`, `MOV_CALL_ARG_TYPE`). A record typed by its narrowed name alone (`<hiring-[:`Candidates Change`]->>`) carries no derivation, so it passes only where that name is asked for. Why: the per-table name is the precise spelling, and a generic function over every table's changes should not have to be written once per table.
- A walk starts at a graph record. A walk rooted at a name holding anything else is refused where it is written, naming what the name holds: `MOV_WALK_ROOT_NOT_RECORD` for a text, a number, a map or a list (`t = "x"; t-[:Role]->`, a map member `d.a-[:Role]->`), and `MOV_WALK_OFF_HELD_RECORD` for a held record through any path, `exists(r-[:Role]->)` included. A name nothing is known of is never refused.
- `listenSettingsBecome` maps a settings key by `contains`: a member of a list field, several values an OR of them (`labels: ["INBOX", "SPAM"]` becomes `m.Labels CONTAINS "INBOX" OR m.Labels CONTAINS "SPAM"`).
- A listen whose hops walk the edge its arrivals carry a record for more than once (`-[:Folders]->-[:Folders]->-[c:Notes]->`, `Notes` carrying `Folders`) is told so where it is written, when the program awaits an edge off that record (`MOV_CARRIED_WAIT_FROM_WALK`, a warning): an arrival carries one record per edge name, so those waits count from where the function walks to the record, not from the arrival.
- `listenSettingsBecome` maps a settings key by `neq` (`field != value`). A mapping may say `fieldChange`: two settings keys that compare the row a hop's records hold before and after the change (`{ hop, field, becomes, current, previous }`). Each row is tested present before a field is read through it (below). With `becomes: "Interview"`, Airtable's `field: "Stage"` becomes `exists(c.Current) AND c.Current.Stage == "Interview" AND (NOT exists(c.Previous) OR c.Previous.Stage != "Interview")`. `field: "Stage"` alone becomes the field changed, an absent row's field counting as absent as in 0.12, so a row created holding it changed it: `(exists(c.Current) AND exists(c.Previous) AND c.Current.Stage != c.Previous.Stage) OR (exists(c.Current) AND NOT exists(c.Previous) AND exists(c.Current.Stage)) OR (NOT exists(c.Current) AND exists(c.Previous) AND exists(c.Previous.Stage))`. `becomes` alone narrows nothing, as in 0.12. The field is checked against the row the rewritten path lands on: where the host narrowed its hops by their WHEREs, the narrowed row, and the fired parameter is retyped to the narrowed landing (``<hiring-[:`Candidates Change`]->>``); where it did not, every table's row (`Row`). A field the row lacks has no rewrite, and the listen is told the fields there are, so `upgrade` never writes a listen that does not check. A field a listen compares by identity rather than by value (a file, json, a structure, or a list of any of them) is rewritten without `safe`, and the listen is told why: it may run on every update where 0.12 ran when the field changed. `listen-fire upgrade` narrows the catalog by the hops a rewrite walks and upgrades the file again against it, so the rewrite is checked as it will run. A rewrite whose field could not be checked because the catalog was not narrowed by its hops is withheld, and its diagnostic names the traversal it would walk (`walks`, a new optional member of a diagnostic): `upgrade` narrows by that too and checks again, and where the table cannot be narrowed the listen keeps its pin and is told why. Describe refuses a `fieldChange` past the path or on a key the mapping also maps, in the same words in `listen-fire` and an embedder's describe.
- `@lf/stripe` is listened to on the `Changes` of the object each event is about, pushed to the connection's door: `pay-[:Invoices]->-[c:Changes WHERE c.Kind == "payment_failed"]->`, and a subscription's, a customer's or a charge's `Changes` likewise. Each object's events are its own change type (`InvoiceChange`, `SubscriptionChange`, `CustomerChange`, `ChargeChange`), whose `Kind` is the event type without the object's prefix and only that object's: `listen-fire check` refuses a kind that never arrives on the edge. A run can wait on a record's next change (`await new inv-[:Changes]->`). Each arrival carries the object as the event had it, so a WHERE on the invoice's hop is judged on the arrival. A 0.12 `listen to pay { events: ["invoice.payment_failed"] }` becomes `pay-[:Invoices]->-[c:Changes WHERE c.Kind IN ["payment_failed"]]->`, its parameter `<pay-[:InvoiceChange]->>` (`listen-fire upgrade`). One naming events of two objects, or none (it heard every event), has no rewrite and is told to write one listen per edge. Stripe's re-send window, three days, is a default lf.yaml's `resendWindow` overrides.
- `@lf/stripe` states adapter protocol 2.6 (`protocolMinor: 6`), as every bundled module whose arrivals carry `parents`, `about` or `occurredAt` does, so a host that speaks less refuses it by name. `listen-fire modules show --json` says the minor a module needs (`protocolMinor`).
- `@lf/airtable` is listened to on a table's `Changes`, walked to by name: `listen to at-[b:Bases WHERE b.Name == "Finance"]->-[t:Tables WHERE t.Name == "Expenses"]->-[c:Changes WHERE c.Kind == "created"]-> fire review`, and from a connection positioned at its base `hiring-[t:Tables WHERE …]->-[c:Changes …]->`. A change is one per row an edit touched: `Kind` is `created`, `updated` or `deleted`; `Current` is the row as the edit left it and `Previous` as it was, each a `record` field read through with `.` and absent where there is no row (`Previous` on a created row; both on a deleted one, as Airtable sends no cells then). Narrowed to one table, its `Changes` land on that table's change type (`Candidates Change`), whose rows are typed by the table's fields: `c.Current.Stage == "Interview" AND c.Previous.Stage != "Interview"` is checked, and `c.Current.Stge` refused where it is written. Every table's changes are `Change`, whose rows are `Row` (`Id`); a function typed by them takes a narrowed listen's changes too. `c-[:Record]->` is the row as it is now, read from Airtable (none once deleted); a listen's WHERE cannot walk it. A table named as another's changes (`Candidates Change`) is refused where its base is described. listen-fire's narrowing walks on from what a narrowed table's edges land on, so the table's change type and its row type exist when the connection is not positioned at a base. listen-fire registers one data webhook per base a listen's tables are in, over every table of the base, whatever number of them the listen watches (`Changes` declares `scopedBy: "Bases"`: `ensureEventSubscription({ edge: "Changes", scope: <base id> })`; at a connection positioned at its base, `Changes` is delivered to the connection, one webhook for it), and keeps only the changes of the tables the listen watches; and one schema webhook (Airtable's `tableMetadata`) per base whose tables a listen narrows (`{ edge: "Tables", scope: <base id> }`). That is 2 webhooks per base, the most Airtable lets one OAuth integration make there ([create a webhook](https://airtable.com/developers/web/api/create-a-webhook)), so a listen over any number of tables of a base fits; a second connection, credential or position over the same base would need 2 more and is refused by Airtable. Folding the two into one webhook per base is a follow-up. A table renamed into a listen's WHERE in a base already watched needs no new webhook, only the listen listed again. `Tables` declares `membersChange: "pushed"`, so a table renamed into a listen's WHERE is watched from the moment Airtable reports the rename, and its changes from before are never replayed. `Bases` is listed again every hour (`membersChange: { relistEverySeconds: 3600 }`; lf.yaml's `resolveEvery` overrides it). A change is named by the base's transaction and the row, so a payload pulled again runs nothing; arrivals say `about` the row and `occurredAt`. A run can wait on a table's next change (`awaitKeys` keys it by the table's id). It states adapter protocol 2.6. The root's `Base` collection is now `Bases`, and a base has `Tables`. Why: a listen that names its table by name follows a rename, which an id in the settings form could not. The `Record Change` type, `listenConfig`, `subscribableEvents`, `subscriptionScopeKeys` and `listEventTypes` are gone. `listen-fire upgrade` rewrites `listen to hiring { base, table, events, field, becomes }` onto the table's `Changes` (`base` and `table` by `Id`, `events` as `Kind IN`, `field` as `c.Current.Stage != c.Previous.Stage`, and with `becomes` as `c.Current.Stage == "Interview" AND c.Previous.Stage != "Interview"`; a connection positioned at the base drops the `Bases` hop) and retypes a parameter typed ``<hiring-[:`Record Change` WHERE `table` == "…"]->>`` as the table's change type (``<hiring-[:`Candidates Change`]->>``). Each rewrite keeps 0.12's meaning, so each is applied without `--all`: one change per row an edit touched runs a listen once per update, as 0.12 did, and a row created holding the value came to hold it, as 0.12 counted. A cell an update empties is absent from `Current`, whether Airtable leaves it out of the payload's current cells or holds it null (then it reads null). Every cell of `Current` and `Previous` is the value its field declares, never the object Airtable sends, so a listen compares them by value: a select by its choice's name, a collaborator (and `createdBy`, `lastModifiedBy`) by its email, a barcode by its text, an AI text by its value, a button by its label, a linked record by its id, a lookup as its values in link order, and an object a formula or rollup computes as its JSON. Attachments stay as Airtable sends them: a `field` naming one is rewritten, but not safely, since a listen compares files by identity. A lookup is declared a list of text, as Airtable holds it. On registering with no webhook held, the module first deletes any webhook at the same door: Airtable keeps a lapsed webhook, disabled, for 7 days, and it may count against the 2 per base. A base's `Tables` and the root's `Bases` are read from Airtable each time they are listed, never from the module's cache, so a listen listed again sees a rename at once, in whichever process lists it. A base holding a table named `Base`, `Table`, `Change`, `Row` or `Tables`, or one named as another table's changes, or a table with a link field named `Changes`, is refused where it is described, naming the table or field to rename in Airtable: those are the names the module gives its own types and edges, and one would shadow the other. The fake Airtable refuses a third live webhook on one base (an OAuth integration's cap of 2), models schema webhooks (`dataTypes: ["tableMetadata"]`), renames a table (`/airtable/control/rename-table`) or a base (`/airtable/control/rename-base`), and makes a table (`/airtable/control/create-table`).
- `@lf/attio` is listened to on a record's `Changes`, pushed through one webhook per connection: `crm-[:Deals]->-[c:Changes WHERE c.Field == "Stage"]->`, and every object's records likewise. Each object's changes are their own record type (`DealChange`, `CompanyChange`, `PersonChange`): `Kind` is `created`, `updated` or `deleted`, and on an update `Field` is the title of the attribute that changed, an enum of the object's attributes, so `listen-fire check` refuses one the object lacks. Each arrival carries the record as Attio holds it after the change, so a WHERE on the record's hop is judged with no read; walk the change's `Deal` (its object's singular) for the record. A change is named by the record and, on an update, the attribute and its value now, so a redelivery runs nothing and the attribute's next change runs again; `occurredAt` is when Attio says the value took effect (a creation: the record's `created_at`). A run can wait on a record's next change (`await new d-[:Changes]->`). It states adapter protocol 2.6. `listen-fire serve` registers the webhook for the edge (`ensureEventSubscription({ edge: "Changes" })`), taking `record.created`, `record.updated` and `record.deleted`. The `Webhook Event` type, `listEventTypes`, `subscribableEvents` and the snapshot trigger are gone. A 0.12 `listen to crm { events: [...] }` heard every object's records, and Attio's objects are each workspace's own, so there is no rewrite: `listen-fire upgrade` holds the pin until it is rewritten by hand, one listen per object.
- `@lf/affinity` is listened to on a record's `Changes`, pushed through one webhook per connection: ``crm-[:`List Entry — Master Deals List`]->-[c:Changes WHERE c.Field == "Status"]->``, and an organization's, a person's or an opportunity's likewise. Each record type's changes are their own record type (`OrganizationChange`, `PersonChange`, `OpportunityChange`, `List Entry Change — <list>`): `Kind` is `created`, `updated` or `deleted`, and when a field value was set or cleared (`updated`) `Field` is the field's name as the record shows it, an enum of the record's own fields, so `listen-fire check` refuses one the record lacks. A deal's stage is a field of its list entry. Each arrival carries the record as Affinity holds it after the change, so a WHERE on the record's hop is judged with no read; walk the change's `List Entry` (`Organization`, `Person`, `Opportunity`) for the record. Affinity names no change, so a change is named by its event and a digest of what it said: a redelivery runs nothing. A run can wait on a record's next change. It states adapter protocol 2.6, and `listen-fire serve` registers the webhook for the edge. `subscribableEvents` is gone; notes and reminders run nothing. A 0.12 `listen to crm { events: [...] }` naming an organization's, a person's or an opportunity's events is rewritten onto its `Changes`, `Kind` compared with the events' kinds. A rewrite of `organization.updated` (and a person's or an opportunity's) is applied only under `listen-fire upgrade --all`, with a note: `Kind == "updated"` also hears each field value set or cleared on the record, which 0.12 heard only as `field_value` events, so add `AND c.Field == null` to hear the record's own updates alone; one naming a list entry's or a field value's event (its list is the workspace's own), a note's or a reminder's, events of two record types, or none, has no rewrite, and `listen-fire upgrade` holds the pin.
- `@lf/telegram` is listened to on `Messages`, a root edge pushed to the bot's webhook: ``listen to tg-[m:Messages WHERE m.`Chat Id` == "42"]-> fire f``. Each message the bot receives is one arrival landing on the `Message` itself, with `Id` (the chat and the message id: Telegram numbers a message within its chat, so a redelivery is the same arrival and another chat's message with the same id is not) and `occurredAt` from its `date`. Telegram cannot list chats, so a listen narrows to one by the message's own `Chat Id`, not by a hop through a `Chats` edge; the host judges that comparison. It states adapter protocol 2.6. `listEventTypes`, the `fires` edge `Message` and the event parse are gone: only plain messages arrive (an edited message, a channel post and a button tap run nothing, as before). A 0.12 `listen to tg {} fire f` is rewritten to `listen to tg-[:Messages]-> fire f`, its parameter `<tg-[:Messages]->>` (`listen-fire upgrade`). A host that took Telegram's events through `preprocessInbound` or `listEventTypes` reads `arrivals` instead.
- `@lf/whatsapp` is listened to on three root edges, one per kind of record that arrives, each its own record type and pushed to the connection's door: `wa-[m:Messages WHERE m.From == "447700900001"]->` (`Message`), `wa-[r:Reactions WHERE r.Emoji == "👍"]->` (`Reaction`, `about` the message it is on) and `wa-[l:Locations]->` (`Location`). A reaction runs only a listen on `Reactions`, never one on `Messages`. Each is named by its WhatsApp id, so Meta's resend of a delivery is the same arrival, at the time Meta stamped it. WhatsApp cannot list conversations, so a listen narrows to one by the sender's number, `From`, on the record itself; the host judges that comparison. It states adapter protocol 2.6. `listEventTypes`, the three `fires` edges, `subscribableEvents`, `defaultSubscribedEvents` and `triggerAcceptsWhatsappKind` are gone: `checkInbound` and `preprocessInbound` answer `arrivals`, no events. A 0.12 `listen to wa { events: ["reaction"] }` is rewritten to `listen to wa-[:Reactions]-> fire f` (`location`: `Locations`; `message`, or no events, which heard messages only: `Messages`), its parameter `<wa-[:Reactions]->>`; one naming events of two kinds has no rewrite and is told to write one listen for each (`listen-fire upgrade`). A host that took WhatsApp's events from the module reads `arrivals` instead.
- `@lf/slack` is listened to on the edge each record arrives on, every one pushed to the connection's door and landing on its own record type: a channel's `Messages` (a `Message`, each top-level message), a message's `Reactions` (a `Reaction`, each emoji added) and its `Interactions` (an `Interaction`, each press). What arrives carries the records above it, so a listen's filter on them is judged on the arrival, with nothing listed: a message and a reaction carry their channel, its `Name` read from the module's cached channel read (``chat-[ch:Channels WHERE ch.Name IN ["deals"]]->-[m:Messages WHERE m.`Mentions App` == true]->``), and a press carries its channel and the message pressed, as Slack sends it with the press. A reaction does not carry its message (Slack's event names it, nothing more), so a listen filtering the message under a reaction is refused (`MOV_LISTEN_UNWATCHABLE`). Each arrival states its record type, `occurredAt`, and (a reaction, a press) the message it is `about`; a channel's `Messages` are waited on by the channel's id, a message's edges by `channel:ts`. It states adapter protocol 2.6.
  - This makes true what 0.13.0's retirement of `callback(…, { once: false })` promised: a standing `listen` on a message's `Interactions` runs once per answer. A message written with `Buttons` may carry a `Topic` of your own (`Topic: "lunch-poll"`), and ``listen to chat-[:Channels]->-[m:Messages WHERE m.Topic == "lunch-poll" AND m.Timestamp WITHIN 3d]->-[:Interactions]-> fire count_vote`` runs on every press on any message that has it, judged on the press itself. Slack keeps no other data on a message that comes back with a press, so the `Topic` is stored as the id of the block its buttons sit in (`lf:<topic>`) and read back from there; a `Topic` without `Buttons` is refused when the run writes it (by name), and with `File` or `Blocks` when the movement is checked. The handbook's Slack section and the field say so.
  - A message gains `Id` (its channel and `ts`, `C…:1700000000.000100`), `Topic` and `Mentions App` (it @-mentions the app: Slack's `app_mention`, or the app's bot user, read with `auth.test`, named in its text). A press walks to the message pressed (`press-[:Message]->`) with nothing fetched. A message a run writes is handed the id it has when listed or arriving (`channel:ts`, where it was the bare `ts`), so the host matches a message that arrives to the write that made it.
  - A 0.12 `listen to chat { events: ["message"] }` or `{ events: ["app_mention"] }` has no rewrite: 0.12 heard a thread's replies too, and a reply now arrives on its thread's `Replies`, so `listen-fire upgrade` says to write one listen on `-[:Channels]->-[:Messages]->` and one on `-[:Channels]->-[:Messages]->-[:Replies]->` (a reply carries no channel record: narrow it by its own `Channel`). `events: ["reaction_added"]` becomes a listen on `-[:Channels]->-[:Messages]->-[:Reactions]->`, its parameter `<chat-[:Reaction]->>`. One naming a message's and a reaction's events has no rewrite and is told to write one listen for each, as is one naming no events, which heard both (the top `events` key's `absent` names `message` and `reaction_added`; an `absent` naming only `byEvent` events chooses by them and is never compared, so an `eq` key may name several).
  - The channel's name and the app's bot user a delivery needs are read through a bounded client: no retries, a 2 second timeout, a rate-limited call failing at once, a failure kept 5 seconds, and deliveries needing the same lookup asking Slack once (`SLACK_LOOKUP_TIMEOUT_MS`, `SLACK_LOOKUP_RETRIES`, `SLACK_LOOKUP_FAILURE_CACHE_MS`, in the module's README). Before, a Slack outage could hold a delivery for half an hour of retries. A lookup that fails does not hold or refuse the delivery: the arrival goes on without the channel, so a listen filtering the channel cannot be judged.
  - Block ids starting `lf:` are reserved for a `Topic`: a message whose own `Blocks` use one is refused, by name. A press on a thread reply written with a `Topic` runs a listen on its channel's `Messages`' `Interactions` as a press on a top-level message does.
  - `listEventTypes`, the `fires` edges `Message` and `Reaction`, `subscribableEvents`, `listenConfig` and the event parse (`slackInboundEvents`) are gone: `preprocessInbound` answers `arrivals`, no events. A host that took Slack's events from the module reads `arrivals` instead.
- `@lf/gmail` listens on `Messages` (each message added to the mailbox, narrowed by `m.Labels CONTAINS "INBOX"` and `m.Query == "…"`, Gmail's own search) and `Labelings` (each label added to a message already there: `l.Label == "Deals"`, or `` l.`Label Type` == "user" `` for the mailbox's own), each polled every minute and shared by the listens with one WHERE. Why: a listen is a traversal, and a label added is its own arrival, not a second delivery of the message. A 0.12 `listen to mail { query, labels }` is rewritten to `Messages`, the inbox when it named no labels; `{ events: ["label_added"] }` to `Labelings`, the mailbox's own labels when it named none. A label removed and added again now fires again (0.12 fired once per message and label), so the `label_added` rewrite is applied only under `listen-fire upgrade --all`, with that note.
- `@lf/gmail` `Labels` carries label names, not ids, on every path: a user label as the mailbox calls it (`Deals`, where a message carried the id `Label_12`), Gmail's own as before (`INBOX`, `SENT`). A walk's `m.Labels CONTAINS "Deals"` is now judged by the name it pushes to Gmail's search, and a listen's arrivals carry the same names it compares. A program that compared `Labels` with a user label's id must compare its name: a check for the upgrade from 0.12 warns wherever a program reads `Labels` (`MOV_FIELD_MEANING_CHANGED`, which does not hold the pin). A labeling's `Label` is the name too (`Deals`, where 0.12's `Added Label` was the id `Label_12`), so `l.Label == "Deals"` compares what the arrival carries.
- `@lf/granola` listens on `Meetings`, the edge past notes are read along: `listen to granola-[n:Meetings WHERE n.Folders CONTAINS "deals"]->`, polled every five minutes and shared by the listens with one WHERE. `Folders` is new: the folder names, lowercased, as 0.12's `folder` compared them. A 0.12 `listen to granola { folder }` is rewritten to it.
- `@lf/dealroom` listens on `Funding Rounds`, the edge past rounds are read along: ``listen to dealroom-[r:`Funding Rounds` WHERE r.Round IN ["SERIES A"]]->``, polled every ten minutes and shared by the listens with one WHERE. `Company Industries` and `Company Locations` are new: the industries, and the cities and countries, of the company that raised. Dealroom judges them (its vocabulary has regions, such as `"Europe"`, that a round never lists), so they are compared with `CONTAINS` (or an OR of them, any of several) only where Dealroom's search can take it: a walk of a company's own rounds, or a listen comparing them inside an OR with another field, is refused where it is written (`MOV_FILTER_NOT_TAKEN`). A 0.12 `listen to dealroom { rounds, industries, hq_locations }`, with `events: ["funding_round"]` or without, is rewritten to it.
- `@lf/evertrace` listens on `Signals` (new signals, narrowed by ``s.`Saved Search` == "…"``, a saved search by title or id) and `List Entries` (a signal added to a list, narrowed by ``e.`List Name` == "…"``), each polled every five minutes with its own cursor. `Saved Search`, `List Name` and `List Id` are new. Only Evertrace can say what a saved search matches or which list an entry arrived on, so a comparison on either that Evertrace cannot take is refused where it is written (`MOV_FILTER_NOT_TAKEN`); a walk of `Signals` by ``s.`Saved Search` == "…"`` reads through the search. A 0.12 `listen to evertrace { search }` is rewritten to `Signals` and `{ events: ["list_entry"], list }` to `List Entries`; one naming both events has no rewrite, so write one listen for each.
- `listenSettingsBecome` chooses a mapping by the event a listen names (`byEvent`), for a module whose events arrive on more than one edge: gmail's `{ events: ["label_added"] }` becomes a listen on `Labelings`, not `Messages`. A 0.12 listen naming events that arrive on two edges has no rewrite; its message says to write one listen per edge. Events of one edge whose mappings differ only by what one compares besides become the mapping that narrows least. One naming an event the mapping does not, beside one it does, has no rewrite either, and is told the module's events.
- `listenSettingsBecome` may spell a settings value as `true` or `false` (`values: { app_mention: true }`), so an event that is a flag of the record becomes a comparison with it (Slack's `app_mention` spells ``m.`Mentions App` == true``). An `eq` key written as a list naming one value compares that value. Both describes refuse a value spelled as anything else, in the same words.
- A listenable edge's `carries` may skip a hop it does not carry: Slack's reaction carries its channel (`carries: ["Channels"]` on a message's `Reactions`), not the message it is on. Each carried hop is an edge into the type the one after it hangs off, or into a type before that one on a path to it; both describes refuse one that is neither, in the same words. A listen filtering a hop between them is refused (`MOV_LISTEN_UNWATCHABLE`), as for any hop an arrival does not carry and listing it is not cheap. One written innermost first is told the order (`'carries' lists hops outermost first, so 'Bases' comes before 'Tables'`).
- An event that chooses its mapping (`byEvent`) is still compared when that mapping maps `events` itself: Stripe's `invoice.paid` chooses an invoice's `Changes` and becomes `c.Kind IN ["paid"]`. A listen that names no events chooses by what the module's own `events` key says leaving them out heard (`absent`), where the module declares no default events: a Stripe listen naming none heard every object's events, so it has no rewrite and is told to write one listen per edge. A message naming the edges of two mappings names each by its whole path when two end on edges of one name (`-[:Invoices]->-[:Changes]->` and `-[:Charges]->-[:Changes]->`).
- A field takes an OR of `CONTAINS` on it when it declares `containsAny` (adapter protocol 2.6): the module matches any of the values. The rewrite of a 0.12 key with several values (gmail's `labels: ["Deals", "Hiring"]`, by name) is offered as safe only where the field declares it; elsewhere the host compares each value exactly, and the fix is offered unsafe, saying so. A key's `absentField` names the field what leaving the key out meant is compared on, when that is not the key's own (gmail's `labels` left out of a label listen meant the mailbox's own labels: `` l.`Label Type` == "user" ``).
- `@listen-fire/engine/public/inbound`: `listenFires(listen, arrival, { adapterType, credentialName? }, nowMs)` (the verdict, or null for an arrival that is not the listen's to judge), `plannedListensOf`, `listenPipeline`, `listenIdentity` and `arrivalTriggerOf`. The pipeline is `listen:<file>:<movement>:<digest>` on both hosts, held to one table of cases (`engine-contracts/conformance/listen-pipelines.json`) that listen-fire's routing and the engine's TypeScript both read; the wasm exports `listen_identity` for it. `landingMisfits({ source, node, landing })`: what of an arrival's landing does not fit the node a listen states it is, the engine's one check (`movement_engine::listen_landing`, which listen-fire calls natively and the wasm exports as `landing_misfits`), held to `engine-contracts/conformance/listen-landings.json`. `landingNode({ source, node })` reads the node once (the wasm's `landing_node`), and `landingMisfits` takes it in place of the source. `arrivalReceiptKey` and `triggerAwaitsOf` (the edges a fired function awaits off its parameter, from the check's stamps). The store's `ArrivalRunStore.startArrivalRun` (the store slot's `events.startRun`, by team).
- `@lf/system`, bundled: the host itself as an ordinary module, with no engine or language support. A program listens to `sys-[e:Events WHERE e.Kind == "Run Failed"]->` (or `e.Kind IN [...]`), and hears a run of another program failing (never a rehearsal), a wait whose record was deleted (`Wait Lost Its Record`, with its `Adapter`, `Edge` and `Record Id`) and a release first run (`Release Applied`) (docs/contracts/system-events.md). Why: a failure, or a wait that will never end, is something a program can act on, and a stranded wait was only visible in `listen-fire runs`.
  - It polls listen-fire's new records door (`/api/public/adapter/<module>/records`, beside the models, OCR and limits doors, under the host token; module-kit's `ctx.records`), every minute by default (`pollEvery` in lf.yaml; the settle lag and page size in the install's env). The first poll only arms.
  - A program is never told of its own listen's failures or waits: each event is `notFor` that run's listen. A failure handler failing on another's failures is a chain the loop breaker pauses at `loopDepth`: the door keeps each fact about a run in the write ledger as that run's own write, and each event is `about` its run.
  - listen-fire never reports `Run Paused` (it fails a run at its cost cap), `Validation Issue` or `Deprecated Version` (it refuses to serve a project that does not check).
  - A 0.12 `listen to sys {}` upgrades to `e.Kind == "Run Failed"`, and `listen to sys { events: [...] }` to `e.Kind IN [...]`.
  - The store slot gains `runs.failed`, `releases.note` and `releases.list`; `waits.open` takes the record's `recordId` and `waits.stranded` answers it (`@lf/postgres-store` migration 15). The engine names the record it opens a wait on (`park.waits.open`'s `recordId`), and `waits.open` fills in the id of a wait a delivery opened without one (a wait that has an id keeps it). `writes.record` replaces the run's earlier write of the same record.
  - `Arrival Not Judged`: a listen that could not tell whether an arrival fires it (its filter reads a field the module could not read, a record the arrival does not carry, or one that does not say its type). listen-fire takes and acknowledges every delivery and never relies on a provider sending it again, so the failure is the host's own: that listen runs nothing for the arrival, every other listen on it runs as usual, and the host keeps the fact once per listen and arrival wherever it judges one undecided (a delivery run inline or drained, a poll). The event carries `Automation`, `Automation Id`, `Edge`, `Record Id`, `Reason`, `At`, and the new `Listen` (the listen's pipeline), `Delivery Id` (the kept delivery), `Arrival Id` (the arrival as the listen names it) and `Attempt`; its `Event Id` is derived from the listen and the arrival, so a redelivery or another poll reports nothing more. It is `notFor` that listen, and `about` the run whose write caused the arrival when one did, so the loop breaker continues that run's chain. An arrival that is itself an `Arrival Not Judged` event is never reported in turn (the module logs it), so two listens on `Events` cannot report each other without end. A poll's page a listen could not judge is kept as a delivery, as one that fires a run is. Why: an arrival a listen could not judge was a log line, and a missing field compared false and was skipped without one.
    - The store slot gains `unjudged.note` (once per listen and arrival, forgetting what is older than `deliveries.retainDays`) and `unjudged.list`; the records door `records.unjudgedArrivals` (`@lf/postgres-store` migration 16; the SQLite state file adds `arrival_unjudged`). A store module that answers `method_not_implemented` keeps and reports none.
  - **`listen-fire listens replay <file>:<movement> --delivery <id>`** (or `--event <Event Id>`) puts a kept delivery through one listen again: the way back from `Arrival Not Judged` once the provider answers. The delivery's kept request is read again by its module (lookups made afresh, under the cursor it was first read against; its signature not checked again, since the request is listen-fire's own capture, and a module that checks its own requests is told it is a replay and skips its signature and timestamp checks: adapter protocol 2.6 `checkInbound`'s `replayed`). Only the arrivals the delivery brought are judged again: the delivery keeps their ids, and a module that reads from a cursor (Airtable), read again, also reports later deliveries' changes, which are left alone. A poll's delivery kept the arrivals the poll read, and those are judged again with the module asked nothing. What it brings is judged against that listen alone, the delivery's other listens left as they are, and a run it fires goes through a delivery's one write (a replay delivery of its own, the run's waits opened with its trigger noted on them) and runs in the command. The listen's receipt holds: a listen that ran the arrival before runs nothing and says so, and `--force` runs it again under a receipt of its own. A listen that still cannot judge it is reported again, and the command exits 1: the fact is kept once per listen, arrival and attempt (0 as delivered, one more per replay), the event's `Attempt` says which, and the `Event Id` names it (`arrival_not_judged:<listen>:<arrival>:<attempt>`). A delivery received more than `deliveries.retainDays` ago is refused by name, as is one that kept no request. Why: an event a listen could not judge needs a way back through that listen, and only that listen.
    - **Every kept delivery keeps the request it was received as**: its body, and of its headers only those its module declares its inbound handling reads (adapter protocol 2.6 `inbound.captureHeaders`, none by default; under a declared scheme also the content type and the delivery id header, which the host reads itself), with the pull cursor it was read against and the ids of the arrivals it brought; a push keeps its body alone. A signature, a token or a secret is never kept: a declaration whose `captureHeaders` names a header that may carry one (`authorization`, `cookie`, `set-cookie`, a signature header, any name holding `signature`, `secret`, `token`, `key`, `auth`, `hmac` or `password`) is refused when the module is described, and a module names the body and query fields that may carry one (adapter protocol 2.6 `inbound.redactFields`), which a kept request drops: `@lf/slack` names its legacy verification `token`. The rest of the body is kept as received, so it holds whatever the provider sent. `@lf/email` keeps `svix-id`, `@lf/forms` `content-type`. It is sensitive: kept no longer than `deliveries.retainDays` (the drain forgets it even when a parked run keeps its delivery), and printed only by `listen-fire deliveries show <id> --request` (`requestKept` says whether there is one). The store slot's `inbound.keepDelivery` takes `delivery.request` and `inbound.delivery` answers it; `unjudged.note` takes `attempt` and `unjudged.list` a `pipeline` (`@lf/postgres-store` migration 16 holds both; the SQLite state file adds `delivery.request`). A store that drops `request` still works, and nothing it kept can be replayed.

- A listen states the type of an untyped landing after its traversal: `listen to hooks-[:Requests]-><Payment> fire paid`. The node must be one the program declares, the fired function's parameter must be assignable to it, and the plan carries it (`ListenPlan.landing`).
- A module may declare `listenSettingsBecome` in its manifest: how its 0.12 settings listens become traversals (the edges from the connection to the listened edge, an alias per hop, the record type a fired parameter was typed as, and the hop, field and comparison of each settings key, what leaving a key out meant, and whether its values were compared lowercased). `listen-fire` carries it into the catalog and refuses, when the module is described, a path naming an edge the module does not describe, a key mapped past the path, a comparison naming no field, or an `absent` its key cannot compare; an embedder's describe refuses the same in the same words (docs/contracts/adapter-protocol.md).
- A module declares how each listenable edge is listened to, and `listen-fire` carries it into the catalog (docs/contracts/adapter-protocol.md, "Declaring a listenable edge").
  - `delivery`: pushed to the connection, pushed per scope (a table), or `polled` every `pollEverySeconds`.
  - `bounded: false` with `boundedBy`: an edge that spans more than a listen should range over (every cron schedule, every team's mail), and the fields whose `==` or `IN [ … ]` narrow it.
  - `carries`: the earlier hops whose records an arrival carries, outermost first. `attributes`: an arrival names the record it is about.
  - `membersChange`, on a hop cheap enough to re-list: how a listen learns its members changed, either `"pushed"` (the module reports its members' changes, as arrivals on the hop's own edge, so nothing re-lists on a clock; such a hop must be `listenable`, or describe refuses it) or `{ relistEverySeconds }`, in seconds.
  - An entry point may declare `listenable` (with `identity`, `version`, `cursor` and the keys above): a listen can then start at the instance, as `cron-[t:Ticks WHERE …]->` will.
  - A field may be of kind `owned`: a named scalar its module parses, such as a cron schedule. One that names no scalar is refused, naming the field. A manifest may declare `resendWindowSeconds`, how long its provider may re-send an arrival.
  - Every number a module declares is a default the operator's `lf.yaml` overrides; the host has none of its own, so the module states each one.
  - A declaration that cannot mean what it says is refused, by name, when `listen-fire` or `introspectAdapter` describes the module: a polled edge without `pollEverySeconds`, `bounded: false` without `boundedBy`, a `boundedBy` field or a `carries` hop that is not there, a hop cheap to list that says nothing of how its members change.
  - The catalog snapshot carries them as optional members, so its version stays 2. A root collection that cannot be listed now says `readable: false`. The checker reads `bounded`, `boundedBy`, owned fields and `readable` (under Checks, below); the rest are read by the listens to come.
  - Why: a standing listen becomes a traversal over the edges a module declares listenable, and only the module knows how its arrivals arrive, what bounds an edge, and how often to poll or re-list.
- A run parked on a record that was deleted says so. The store marks such a wait stranded and keeps it parked, until the record reports again (docs/contracts/stranded-waits.md).
  - `listen-fire runs` lists the run `parked (stranded)`; `--json` gives each run `stranded`.
  - `listen-fire runs show` lists each stranded wait under `stranded`, saying what it waits on: `waiting on Interactions of slack C1:… — its record was deleted, so nothing will arrive; a race with a sleep is the way out`.
  - Why: from 0.13 such a wait never resolves, so a run stuck on one would otherwise look like any parked run.
  - Store modules: `waits.log` answers `{ wakes, stranded }`, and `waits.stranded` reads one run's stranded waits or every run's a page at a time (the feed `@lf/system` will read). `waits.open` takes a `null` key for a record already gone; `waits.arrivals` answers no `gone`. `@lf/postgres-store` gains migration 11; the SQLite state file rebuilds its wait rows once. The engine's `park.waits.open` takes `gone: true` in place of a key, and park state 3 holds a wait id for every edge (docs/contracts/store-slot.md, host-families.md).
- A listen can be written as a traversal: `listen to chat-[:Channels]->-[m:Messages WHERE m.Topic == "lunch-poll"]->-[:Interactions]-> fire count_vote`. It ends on an edge its module announces arrivals on, and the function it fires is called with what lands there.
  - The check answers a plan for each such listen (`listens` on the engine's `check.program` answer; `ListenPlan` in `crates/movement-parser`, `listenPlanSchema` in `@listen-fire/engine-contracts`). Per hop it says which part of the `WHERE` the module takes, which part the host checks, and how the host honours a filter on a hop before the last: judged on each arrival, when the arrival carries that hop's record (`carries`), or by listing the hop's members, when every hop down to it declares how its members change (`membersChange`). When the last edge is pushed per scope (`delivery: scope`), every hop before it is listed, filtered or not: the host lists the heads to subscribe to each.
  - Two listens with the same plan are one listen too many (`MOV_LISTEN_DUPLICATE`), however their hops' aliases are spelled. As for the settings form, a lane's name (`listen as "…"`) does not make another listen.
  - Both hosts run a traversal listen by its plan (below); the settings form is retired (under Checks).
  - Editors: after `listen to x-[`, completion offers the edges a listen can take, those it can end on first.
  - Why: a standing listen is a traversal over the edges a module declares listenable, checked as a wait is, so the host can push filters to the module and never range over what it cannot watch.
- One judge decides whether an arrival fires a traversal listen, the same on both hosts: `judge_arrival` in the engine (`crates/movement-engine/src/listen_judge.rs`), reached from TypeScript through the wasm as `judgeArrival` (`@listen-fire/engine/public/inbound`, beside `listenPlansOf`, which reads the plans off a check answer).
  - It judges only the hops the plan judges on arrival, each against the record the arrival carries for it. A hop's checked part is always evaluated; its taken part too, unless the arrival says its module applied it (`takenApplied`).
  - Its verdict is `{fires: true}`, `{skips: n}` (the hop whose filter fails), or `{undecided: reason}`. An arrival is undecided when it lacks a record a filter reads, or when its module did not apply a filter on a field only the module can evaluate. A hop that fails decides over one that is undecided.
  - A plan's hop names those fields (`owned`). The engine contracts' expression schema now keeps a hop's alias read (`fieldOnly`) and takes `within`, `negate`, an object literal's spreads, `llm`'s `tier`, `only` and `sort`, and an expression as an aggregate's `orderBy` (every shape the Rust lowering writes is held to `conformance/expression-samples.json`); the TypeScript check answer carries `listens`.
  - Both hosts are held to the cases in `packages/engine-contracts/conformance/listen-arrivals.json` (`listenArrivalCasesSchema`). `listen-fire` and the embed host both call it.
  - Why: an arrival must fire the same listens whichever host receives it, and a filter the host cannot judge must be said, never guessed.
- `listen-fire` runs a traversal listen on what a module reports landed on its last edge (adapter protocol 2.6). `listen to crm-[c:Company WHERE c.Name != "Ignored"]-> fire welcome` runs `welcome` for each company the CRM reports, its parameter bound to the company that landed, as a wait binds what lands on its edge.
  - Arrivals reach it from a delivery (`preprocessInbound`, `checkInbound`'s `accepted`) or a push to the `wake` door. Each is judged against every traversal listen on its edge that hears the connection it came for (the judge above). A delivery's events still go to the listens in the settings form only, and its arrivals to traversal listens only.
  - The same arrival (its edge, key, identity and version) delivered again runs a listen once, saying `has run the arrival … before`. One the listen's `WHERE` refuses runs nothing, and says so only under `LF_LOG=debug` (a new variable: `debug` adds the lines that explain why something ran nothing when nothing went wrong). One the judge cannot decide runs nothing either, and its reason is said once per delivery.
  - A traversal listen's pipeline is `listen:<file>:<movement>:<digest>`, the digest being the first 8 hex digits of the sha256 of the listen's identity. So two listens in one file that fire one function each run once for an arrival both take, and `notFor` names one of them. A listen in the settings form keeps `listen:<file>:<movement>`.
  - A traversal listen's pipeline changes when its plan changes (an edited `WHERE`, or a module schema change that alters the plan), and its receipts and the `notFor` that names it change with it: an arrival delivered again across such a change runs the listen again.
  - A listen that would never fire is named where it is written when a project is served: a traversal listen the check refuses, one that cannot be planned because the catalog does not load, or a listen on a connection the file does not make (a file cannot export a connection, so one imported from another file is refused by name). Before, a listen of the settings form on such a connection was dropped without a word.
  - A run it starts is handed the arrival as its event (`triggerType: "arrival"`, with `arrival: { adapterType, edge, landing, parents? }`), shown by `listen-fire runs show`.
  - Adapter protocol 2.6: an arrival on a root edge (an entry point declaring `listenable`) names no `key`, and is not logged for waits. An arrival may carry `parents` (the records of the earlier hops its edge `carries`), `about`, `notFor` (the listen it must not run, by its pipeline) and `takenApplied`. `listen-fire` and the engine speak 2.0 to 2.6; a module reporting a root arrival states `protocolMinor: 6`. The example CRM's companies are a listenable root, each reported as an arrival beside its `company.created` event.
  - A traversal listen's hops are walked when `listen-fire` narrows a connection's schema by a `WHERE`, as an `await`'s are.
  - Why: the plans the check writes are what a host watches, so a listen fires on what lands on its last edge and its filters are judged one way, never on a module's settings.
- `listen-fire` polls a polled listenable edge once per connection, edge, filter the module takes and scope, shared by every traversal listen on it (adapter protocol 2.6). Before, a polled source was polled once per listen.
  - The call is `poll({ edge, filter?, scope?, cursor? }) → { arrivals, cursor? }`: `filter` is the part of the listens' `WHERE` on the edge the module takes, and an arrival says `takenApplied: true` only when the module applied it, so the host checks the whole filter on any other. Two listens with different taken filters are two polls; two that differ only in what the host checks share one.
  - Each poll is a `poll_edge` work row (a new kind for `listen-fire drain --kinds`), so two workers never poll one edge at once. Its first poll only sets the cursor: what was there before fires nothing. After that, each arrival is logged for the waits and judged against each listen sharing the poll, each running once per identity and version: a record edited so that it newly matches a filter is a new version, so it fires.
  - The interval is the operator's `pollEvery: { <credential>: <duration> }` in `lf.yaml` for the connection (a connection that uses no credential is named by its module), else the edge's `pollEverySeconds`. listen-fire has no interval of its own.
  - An entry point may declare its root collection's `capability` (`{ filter: "native", supportsLimit: false }`), as a reference does its edge's: a host that asks for no root descriptor, as listen-fire does not, reads what a root edge takes there.
  - Two connections of one module and credential that differ only in their position (`connect airtable { base: "CRM" }` and `{ base: "Hiring" }`) are polled apart, each in its own position.
  - `listen-fire run --poll <movement>` polls at once each edge a traversal listen firing it is on, once for every listen sharing the poll, as it polls the settings form's sources.
  - Why: a poll costs the outside system, so the listens on one edge share it, and the operator sets how often it is paid for.
- `listen-fire` watches a traversal listen whose earlier hop it resolves (`listen to f-[b:Boards WHERE b.Name == "Ops"]->-[n:Notes]-> fire a`) on the records those hops land on, its heads: the last edge is polled or subscribed to once per head.
  - The heads are read through the engine, as a run's walk reads them (each hop's `WHERE`, the part the module takes and the part the host checks), with no run row. They are read when a session that routes listens first opens on the listen (an edited listen is a new one, read afresh, and so is one whose connection is constructed with another credential or other arguments: its receipts are its own too), and kept in the store (`listens.states`, `listens.claimResolve`, `listens.saveResolution`, `listens.setPaused`; `@lf/postgres-store` migration 12). One process reads a listen at a time, under a hold the store keeps; two opening at once read it once. A read that meets another process's hold is made again once that hold is let go or lapses (the listen's `resolve_listen` row, tried again while the hold stands), so neither a report of a parent's change nor a process that died while reading leaves the listen unread.
  - The store's heads are the ones watched: every process routing the listen watches what the store keeps, whichever process read them. A drain reads them at each pass, and `listen-fire serve` moves its webhooks with them, so a `resolve_listen` pool beside the polling workers moves what they poll.
  - They are read again as the hop's module declares: every `membersChange: { relistEverySeconds }` (a `resolve_listen` work row, a new kind for `listen-fire drain --kinds`; `lf.yaml`'s `resolveEvery: { <credential>: <duration> }` overrides it), or, for a hop declaring `membersChange: "pushed"`, on each arrival on that hop's own edge, with no row: `listen-fire` polls or subscribes to that edge for the listen itself, sharing the poll or subscription of any listen on it, and those arrivals fire nothing of their own. A listen with neither, and no `resolveEvery`, is read only as a routing session opens: said once as it opens, and `listen-fire listens` shows it `resolved at open only`. Between two reads a record renamed out of the filter keeps firing, and one renamed in does not. A head that drops out loses its cursor: if it comes back, it is watched from then, and what changed while it was out never fires.
  - An arrival under a record the listen does not watch runs nothing. An arrival that names no record it is under, from a poll or a subscription made for one head, is under that head, for the waits that log it as for the listens. An edge pushed to the connection (`delivery: connection`) is one subscription for all a listen's heads, its arrivals naming the head each is under; an edge polled or pushed per scope is one per head.
  - A listen whose hops match more records than `lf.yaml`'s `listenScopeLimit` (default 500) is suspended, watched nowhere, until they match fewer: `LISTEN_SCOPE_LIMIT: <file>:<movement> matched more <position>s than its limit of <limit>; …`. The read stops one record past the limit, so such a listen is never read whole. One whose read fails keeps watching what it watched, and `listen-fire listens` dates it by the read it kept: `LISTEN_RESOLVE_FAILED: …`. Each is printed when a routing session opens and whenever it changes (a cleared one says the listen watches again), and is read again at the next open.
  - `listen-fire listens` prints one line per traversal listen: its traversal, how each hop's filter is honoured (`arrival`, `resolved`, `unfiltered`), what it watches and when it last resolved, and whether it is ok, failing or paused, noting a listen whose arrivals the loop breaker cannot match to a write (they name no record they are about, and land on records no write to their module makes), and one on a module that does not read a record back (a write that changes nothing is still sent). `listen-fire listens resume <file>:<movement>` lets a paused listen fire again; a read of the listen never undoes a pause or a resume made meanwhile.
  - The engine takes a `walk` entry beside `segment`: a segment's input plus `connection`, `hops` (a listen plan's hops) and an optional `limit`, walked through the program's own connections, answering the records they land on as positions; with `limit`, it stops once its last hop lands on more than `limit` distinct records, a record two paths land on counted once, paging no further. listen-fire reads the heads through it, from the plan, never from the listen's text, so it reserves no name in the program. No language behaviour changes.
  - A hop listen-fire reads that hangs off a record, whose module reports its changes per that record (`membersChange: "pushed"` with `delivery: scope`: Airtable's `Tables`, one schema webhook per base), is watched once per record it hangs off: listen-fire lists those records in the same walk as the heads, keeps them beside them (`listens.states`' `parents`), and subscribes to the hop's edge under each, so a change reported for any of them lists the listen again. Those records move the webhooks when they change, even when the heads do not: a base renamed into a listen's WHERE that holds no matching table yet is watched for one. They count against `listenScopeLimit` too, and an overflow names their type (`matched more Bases than its limit`).
  - An edge pushed per scope may name an earlier hop it is subscribed per (`scopedBy`, a module's declaration: Airtable's `Changes` by `Bases`): listen-fire then subscribes once per record that hop landed on for the listen, listed in the same walk as the heads and kept beside them, not once per head, and keeps only the arrivals under the listen's own heads (each still names the head it is under). Why: Airtable allows an OAuth integration 2 webhooks per base, so a webhook per table watched could not watch a second table of a base. Describe refuses a `scopedBy` on an edge not delivered per scope or on a root collection, or naming a hop that some path to the edge does not come through, in the same words in `listen-fire` and an embedder's describe. A listen's declarations are read from the schema of its connection's own position (a connection positioned at a base may declare otherwise than one walking to it), where they were read from its credential's alone.
  - Why: before, such a listen was named in a warning and watched nowhere. A filter on a parent changes only when the parent does, so it is re-checked on the module's cadence, and a filter that matches too much is refused by name rather than costing a poll per record.
- `listen-fire serve` subscribes for the arrivals on an edge the module pushes to the connection or per scope (`delivery: connection` or `scope`, adapter protocol 2.6): one webhook per connection, position, edge, filter the module takes and scope, shared by every traversal listen on it. Before, a traversal listen on a pushed edge registered no webhook.
  - The call is `ensureEventSubscription({ edge, filter?, scope?, callbackUrl, current? })`. `removeEventSubscription` and `refreshEventSubscription` name the same `edge`, `filter` and `scope`, and so does the registration anew of one that lapsed.
  - Each webhook has its own door (`/api/public/webhook-sync/<provider>/<credential>/edge-<16 hex>`) and secret, kept in the credential's `edge_subscriptions`. An arrival delivered there is judged only against the listens sharing that webhook, so a filter the module applied for one listen never decides another's. An event delivered there reaches no listen of the settings form.
  - A webhook no listen shares any more is removed when the files change, as a settings-form webhook is.
  - Why: what a module pushes is paid for per subscription, so the listens on one edge share one, and each delivery is judged by the listens it was asked for.
- A module can declare that a field of what lands on an edge takes the text literals the write wrote at a path, with `literalsFrom` on the edge's reference: `[{ "at": ["Actions", "Value"], "from": "Buttons[].Value" }]`.
  - After `msg = write ch-[:Messages]-> { …, Buttons: [{ Text: "Pursue", Value: "pursue" }, { Text: "Pass", Value: "pass" }] }` and `i = await msg-[:Interactions]->`, the `Value` of each action `i` carries is `"pursue" | "pass"`.
  - Comparing it against a value no button offered is refused (`MOV_ENUM_UNKNOWN_VALUE`, with a did-you-mean).
  - A value at that path that is not a text literal, such as a name, leaves the field its declared type, with a warning (`MOV_WRITE_GENERIC_UNTYPED`) naming the path.
  - A write that sets the path with no values, such as `Buttons: []`, is told so with a warning (`MOV_WRITE_LITERALS_EMPTY`): no answer can carry a value from it, and the field keeps its declared type.
  - A module's `literalsFrom` is refused when its schema is read if `from` does not parse, if `at` names no field of the landing, if the edge or a reference on the way lands on more than one type, or if the field is not a single text field.
  - The catalog snapshot carries it on `EdgeSchema` as `literalsFrom?`, an optional member.
- The check's answer to the engine (`check.program`) carries two more stamps, which an embedder that answers it passes on as it passes the others:
  - `opensWaits: [edge…]` where a record enters the run (a bound write, a binding that reads records, a traversal block's head, a function's parameter) and the program awaits those edges off records of its type, in any file it links;
  - `listsFirst: true` on a plain `await` of an edge that can also be listed.
  - `carriedAwaits: { <record type>: [edge…] }` on the parameter of a function a listen fires: the edges the program awaits off each record type the listen's arrivals carry. It is the host's, which opens those waits as it keeps a delivery; the engine passes it over.
  - The engine refuses any of them on a node it does not fit, as it refuses the others.
- The store keeps a run's waits on listenable edges, and a log of the arrivals modules report on them.
  - A wait reads what was logged after a mark taken before the write that may answer it, so an answer that arrives while the write is still running counts.
  - Each arrival counts once per wait, by its identity and version. Without a version, a record counts only when it is created.
  - A wait keeps, per record, whether the record matched its `WHERE` last time, so an arrival counts when the record newly matches.
  - Every arrival is kept an hour, and longer while a waiting run reads it; the drain forgets the rest, as it forgets old deliveries.
  - Store modules (a change to the store slot): six new methods, `waits.mark`, `waits.log`, `waits.open`, `waits.arrivals`, `waits.note` and `waits.sweep`; `parks.commit` takes `{ kind: "wait", waitId }`. `waits.log` queues a `wake_await` row per wait it answers in its own write, so an arrival pushed to the `wake` door loses no wake to a crash between the log and the rows. A store module must serve them for a run that awaits a listenable edge; the drain still runs over one that does not, and sweeps no arrivals there. The cases every store is held to are `packages/engine-contracts/conformance/store-waits.json`. See `docs/contracts/store-slot.md`.
  - A Postgres store gains `lf.arrival`, `lf.wait_row` and `lf.wait_seen` (migration 9): run `listen-fire connect @lf/postgres-store` once to apply it.
  - Why: a wait that registers only when it is reached misses an answer that comes back during the write that asked for it.
- Adapter protocol 2.5: modules report arrivals, and `listen-fire` logs them. `listen-fire --version` reads `adapter protocol 2.0–2.5`.
  - Store modules: `inbound.keepDelivery` may carry the delivery's `arrivals`, logged in its write after the receipt, and answers the wake rows it queued (`wakes`). A store module whose manifest lists no `waits.log` keeps no arrivals: a delivery that reports some is refused before anything of it is kept (503 `arrivals_not_kept`, naming the module and `waits.log (adapter protocol 2.5)`), so its sender sends it again. See `docs/contracts/store-slot.md`.
  - An arrival reported again with the same identity and version on the same record's edge within the hour is logged once (`waits.log` skips the repeat), so no retry wakes a run twice. One without an identity is never a repeat.
  - A module with listenable edges answers `awaitKeys`: the key each record's edge is waited on under, read off the records alone.
  - It reports what lands there as arrivals, each naming its edge, its record's key, its identity and its landing: beside the events `preprocessInbound` answers for a delivery, on `checkInbound`'s `accepted` (`accepted(events, { arrivals })` in the module kit), or pushed to the `wake` door as `{ arrivals }`.
  - `listen-fire` logs each one and queues a wake for each run waiting on that record's edge. A delivery's arrivals are logged in the same write as its receipt, so a redelivery logs and wakes nothing again; its events carry the log's mark after them, so a run the delivery starts never waits for the delivery's own arrivals.
  - An arrival without an identity is refused, naming it: `arrival 0 on 'Comments' has no identity` (400 at the `wake` door; the delivery's failure otherwise).
  - The acme example's CRM answers `awaitKeys`, pushes each comment as an arrival, and reports the comments a webhook delivery carries, each by its id.
  - Why: a waiting run reads the arrivals logged since it began waiting, so one that lands during the write that caused it is never lost, and whether it matches is decided by `listen-fire`, not the module. See `docs/contracts/adapter-protocol.md` ("Waiting on your system").
- `@lf/slack`: a message can carry buttons, and a run waits on the message for a press.
  - `Buttons: [{ Text: "Approve", Value: "approve" }, …]` on a message write posts the text with one button per entry. Buttons are never written with `Blocks` or `File`: the check refuses it, and so does the module (`a Slack Message's Buttons can't be combined with Blocks or File`). They need the `Message` text. The module refuses, naming the field, a button without its `Text` or `Value`, and Slack's limits: at most 25 buttons, 75 characters on a label, 2000 in a value, and 3000 of `Message` text above them.
  - `press = await msg-[:Interactions]->` waits for a press on the message. A press is an `Interaction { Id, At }`, its `Actions` the controls used (`Action { Value, Text }`) and its `By` the member who pressed. `only(press-[:Actions]->).Value` is one of the `Value`s the buttons were written with, so a comparison with one never offered is refused (`MOV_ENUM_UNKNOWN_VALUE`). A press on a control in `Blocks` arrives the same way, its value unchecked.
  - `await msg-[:Replies]->` takes the first reply already in the thread, oldest first, or else the next to arrive; `await new` only the next. A reply that mentions the app counts once, though Slack sends it twice.
  - A deleted message leaves both waits waiting: race them with a `sleep`.
  - The module moves onto adapter protocol 2.5: `awaitKeys` names a message by its channel and `ts` (a thread by its root), and presses, thread replies and deletions arrive with the inbound delivery as arrivals. It no longer offers `resolveAwait` or `wakeKeys`, and states protocol minor 5.
  - Why: the expense approval that needed two callbacks, their ids in Block Kit JSON and a result slot each is a write with buttons and one wait on the message.
- The webhook door reads a delivery sent form-encoded (`application/x-www-form-urlencoded`) as well as JSON. Its signature is checked over the raw bytes, and the module reads the form's fields: each is text, and one sent more than once is the list of its values. Why: Slack posts a press on a message's control as `payload=<json>`, verified with Slack's own signing secret, at the same door as its events.
- A Slack delivery (`slack_v0`) whose `x-slack-request-timestamp` is more than five minutes from now is refused 401, on `listen-fire` and the platform alike. Why: Slack's own advice; without it a captured request could be replayed for ever.
- `listen-fire serve` prints the door of every connection a program makes to a module that announces arrivals (`awaitKeys`), as well as those a listen names. Why: a press on a message's buttons, or a reply a run awaits, reaches the run through that door, and a project that only waits on Slack (no Slack listen) had no door printed to point Slack's Interactivity and Event Subscriptions at. The Slack handbook section says to point both there.
- On `listen-fire`, a delivery to a connection's door (`/hooks/<module>/<credential>`, the URL `listen-fire serve` prints) is verified with the install's webhook secret when the credential holds none of its own, for every signature scheme. Before, only a module that checks its own inbound fell back; a Slack connection's door, whose signing secret `listen-fire connect` puts on the install, refused every delivery.
- A module can declare that what lands on an edge is typed by a node the write names, with `answerShapeFrom: "<field>"` on the edge's reference. The field is a writable `json` field of the record the edge hangs off.
  - After `node Refund { Approve: <boolean>, Note: <text | null> }`, `form = write forms-[:Forms]-> { Title: "…", Fields: Refund }` and `s = await form-[:Submissions]->`, `s.Approve` is a boolean and `s.Note` is text or null, beside the landing's own fields. Comparing `s.Note` with a number is refused (`MOV_COMPARE_TYPE_MISMATCH`), and reading a field the node does not declare is refused (`MOV_UNKNOWN_PROPERTY`).
  - The field must name a node declared in the file, or a second name for one: `Fields: { Approve: true }` is refused (`MOV_ANSWER_SHAPE`).
  - The node cannot declare a field the landing has already: `node Refund { Id: <number> }` against a landing with an `Id` is refused at the write (`MOV_ANSWER_SHAPE`), naming the field.
  - The module receives the node's fields as that field's value, `{ "fields": { "Approve": "boolean", "Note": { "kind": "maybeAbsent", "of": "text" } } }`: the check stamps them on the field's value (`nodeSchema`, a new stamp in `check.program`'s answer, which an embedder passes on as it passes the others).
  - A module's `answerShapeFrom` is refused when its schema is read if it names no field of the type the edge is on, or one that is not a single writable `json` field, or if the edge lands on more than one type.
  - The catalog snapshot carries it on `EdgeSchema` as `answerShapeFrom?`, an optional member.
  - Nothing in the language knows a form: the edge names the field.
- `@lf/forms`: a form at a link, answered once. `forms = connect forms_module` (no credential), then `form = write forms-[:Forms]-> { Title: "Approve the refund?", Fields: Refund }` makes a form whose fields are the `Refund` node's; `form.Url` is its link, and `await form-[:Submissions]->` waits for its answer, typed by `Refund`.
  - The link is the module's door under `listen-fire serve`, at lf.yaml's `publicUrl` (or `listen-fire serve`'s own address), with an unguessable id. A browser gets the form; `Accept: application/json` gets `{ title, fields }`, each field's `type` and `required`.
  - A POST of JSON or a form records the answer once (200 `{ "outcome": "recorded" }`). A value of the wrong kind is answered 400 `{ "outcome": "mismatch", "message": "'Approve' must be true or false" }` and records nothing; a different second answer is answered 410 `{ "outcome": "answered" }`; a link to no form, 404.
  - The same answer posted again is the same answer: reported again under the same identity. Why: the host refuses to keep an answer its store cannot keep (503), and the sender's retry must not then be told the form was answered.
  - A form is written, never listed (`Form` is not readable): its link is all that guards it, so only the program that wrote it holds it.
  - A form never expires: a wait on a person sits in a `race` with a `sleep`.
  - Why: an answer that comes back through no system the program uses needs somewhere to be given, and a module serves it as any module serves its door.
- A module that checks its own inbound requests may answer a page (`reply(status, { html })`, sent as `text/html`), and may name what the door answers once it keeps an accepted request (`accepted(events, { arrivals, reply })`), in place of the door's own acknowledgement.
- `listen-fire` sends each call to a module that takes inbound requests the URL they reach it at (`inbound: { url }` on the request, module-kit's `ctx.config.inboundUrl`): the install's door under lf.yaml's `publicUrl`, else under `listen-fire serve`'s own address. A module hands out links to itself with it.
- A module's acceptance's `reply` is refused by `listen-fire` unless its status is a success (200–299), as the adapter protocol and the TypeScript client say.
- A module `listen-fire` starts keeps its `ctx.kv` in its own folder (`.lf/externals/<name>/`) unless its install names another `MODULE_STATE_DIR`. Before, `ctx.kv` refused unless the install named one.
- `listen-fire modules` lists every module this `listen-fire` can install, the bundled `@lf/*` ones, with a line on what each is and which the project has installed. A bare `listen-fire connect` prints the same list; it listed only the slot modules and what the project already held.
- `listen-fire modules show <module>` summarises one module in a screenful, read from the module itself: the record types it reads with their fields and edges, whether it writes (`@lf/stripe` is read-only) and what, the events a `listen` can name, its credential and settings, and the `connect` flags it needs. It needs no credential. A module whose schema comes from the connected account says so instead of describing: its manifest now says `introspectedSchema` (an optional field of the adapter protocol's manifest, set by Airtable, Attio, Affinity and Google Sheets). `--json` gives the same facts.
- `listen-fire connect <module> --yes` asks nothing. Each answer comes from a flag (`--setting <name>=<value>`, `--server-secret`, `--webhook-secret`, `--client-id`, `--client-secret`, `--redirect-port`) or from its default, and a webhook secret is generated and said to be. When an answer has neither, the command names every flag it needs and writes nothing. Before, `--yes` still asked: with no terminal it hung for input or failed with "the input ended before every question was answered", and left no external behind. Without `--yes`, questions are still asked, and input that ends names the flag that would have answered.

- `listen-fire` breaks loops itself: a chain of writes and arrivals longer than `lf.yaml`'s `loopDepth` (default 10) runs pauses the listen that would continue it, by name.
  - A run's writes can fire more runs: a two-way sync hears its own write come back, and two automations can feed each other. `listen-fire` keeps each record write a run sends, the moment its module answers it (the store's write ledger, `writes.record` and `writes.depth`; `@lf/postgres-store`'s migration 14).
  - An arrival on a record a run wrote at most `loopWindow` (default `20s`) before it happened continues that run's chain. It is matched by the record it is `about` and by its landing; it is measured to its `occurredAt` (adapter protocol 2.6, new), the time its provider stamped, so an echo a poll finds late is still the write's; one without is measured to when `listen-fire` takes it.
  - The listen whose arrival would start run `loopDepth + 1` is paused: "LISTEN_LOOP: <file>:<movement> is paused: this arrival would start run 11 of a chain of writes and arrivals (<run ids, oldest first>); \`listen-fire listens resume <file>:<movement>\` once the loop is broken" (with the default depth). While it is paused, each arrival it would run is said (`held: the listen is paused (LISTEN_LOOP)`), counted and not run: `listen-fire listens` shows the count (`paused: LISTEN_LOOP: …; 3 arrivals held and not run`), and `listens resume` clears it and lets the listen fire again. A held arrival is not run on resume: a run then would start a chain of its own and the loop would go round again. `listen-fire runs show` lists a run's `chain`. A store that cannot answer or keep the write ledger fails loudly (the delivery is tried again; a write's call fails after the write was sent): the breaker is never silently off.
  - A write that would change nothing is still not sent where the module lists `readRecord` (its outcome is `noop`), so a two-way sync's echo writes nothing and its chain ends: Affinity, Airtable, Attio, Dealroom, Evertrace, Gmail and Google Sheets read a record back; Slack, Stripe, GitHub, Granola, Telegram, WhatsApp, email and webhook do not.
  - A configured loop guard (`core: { loopGuard }`) is still told of each write but never asked whether an arrival is an echo (`guard.isEcho`): an operator running one loses its echo suppression, and the loop breaker replaces it. The slot retires in a later release.
  - Why: `suppress_self` leaves the language; the host protects every listen from loops, guard or none, and a loop that would run forever stops loudly. An arrival seconds after a write is the write's; later, a person more likely acted.

### Removed

- `cron`, `manual`, `@lf/email`, `@lf/webhook`, `@lf/github`, `@lf/gmail`, `@lf/granola`, `@lf/dealroom`, `@lf/evertrace`, `@lf/stripe`, `@lf/attio`, `@lf/affinity`, `@lf/airtable`, `@lf/telegram`, `@lf/whatsapp` and `@lf/slack` declare no `listenConfig`, `subscribableEvents`, `fires` or event types: each listens on its edge.
- Embedders: the Rust embed's `Listen` (`embed::listens`) loses `events` for `path` and `edge`: the traversal as written (`world-[m:Monsters WHERE m.Level > 3]->`) and the edge it ends on, which an embedder routes an arrival by. A listen in the settings form is left out. `events` was read from a settings listen's `events:`, so it was always empty for a program that checks under 0.13.
- `module-kit`'s `EntryPoint` loses `fires`: a root a listen starts on declares `listenable` in its `rest`. A module still declaring `fires` or `firesOn` on an entry point or a reference, or `subscribableEvents`, `defaultSubscribedEvents`, `listenConfig` or `subscriptionScopeKeys` in its manifest, is refused at describe by name (`'{name}' declares '{key}', retired in 0.13: declare a listenable edge …`), by listen-fire and by the engine-contracts schemas.
- The TypeScript engine's settings-listen helpers are gone: `collectFileListeners` and `FileListener` (`public/embed`, `public/inbound`), `listenerHearsDelivery`, `eventMatchesTriggerScope`, `eventConfigList`, `channelScopeMatches` and `FieldChangePayload` (`public/inbound`), and the conformance table `listen-field-change.json`. A listen is read from its plan (`listenPlansOf`, `plannedListensOf`); which connection a listen hears is still `listenHearsCredential`, and the connection a listen is on is `listenConstructionsOf`.
- `engine-contracts`: `AdapterManifest` and `Adapter` lose `triggerConfig`, and the manifest loses `subscribableEvents`, `defaultSubscribedEvents`, `listenConfig` (with `ListenConfigKey`) and `subscriptionScopeKeys`. The wire manifest (`WireManifestResult`) refuses each of those four by name, in the words `listen-fire`'s describe uses, where it stripped them. `trigger_config` is now `config_blocks` (`public/adapter-config` re-exports it): `ConfigBlock`, `isValueBlock` and `zodFromConfigBlocks` stay; `TriggerConfigField`, `zodFromTriggerConfigFields` and `firstTriggerConfigError` go; `TRIGGER_SLUG_PATTERN` is `SLUG_PATTERN`; a text block loses `routingKey` and `unique`, which said how an inbound event found its trigger.
- **The settings poll and the events form of `ensureEventSubscription` leave the protocol and the host.** `poll` is asked only for an edge and answers `{ arrivals, cursor? }`; a 0.12 `{ events, checkpoint }` answer is refused, naming `arrivals`. The `poll_listen` work kind is gone: queued rows are deleted, and `listen-fire drain --kinds poll_listen` is "not a kind of work". A webhook a 0.12 listen registered is removed (`removeEventSubscription` keeps the 0.12 form for that alone). module-kit's `PollInput`, `PollAnswer` and the events form of `Adapter.ensureEventSubscription`, and engine-contracts' `WirePollListenInput`, `WirePollListenResult` and `WireEnsureEventSubscriptionInput`, are gone. Why: a 0.13 listen is a traversal, and nothing a settings poll or an events webhook brings can fire one.
- **`listen-fire deliveries replay` is retired**: it says so and names `listen-fire listens replay <file>:<movement> --delivery <id>`. `listen-fire deliveries` and `deliveries show` stay. Why: every delivery under 0.13 brings arrivals, and an arrival is put through again by the listen that holds its receipt, so the command had nothing left to queue.
- A story analysis's listen node loses `events`, `narrowing` and `eventTypes`, which only a settings listen filled; `path` says what it listens to. The story contract stays version 2, which is unreleased. A version 1 story's listen node is read without them.
- **The `emit` push door is retired**: it answers 410 `{ "error": "emit_retired" }` once authenticated, saying that a listen is a traversal fired by arrivals and pointing to `wake` and the adapter protocol. In 0.12 an emitted event ran the listens that heard its type; a 0.13 listen has no event to hear, so the door would have accepted a body and run nothing. `wake` is the push door. Embedders: the TypeScript engine's `answerEmit` refuses the same way, `emitEvents` and `AdapterEmitBody` (`engine-contracts`) are gone, and `PushStore` loses `eventTypes`, `capture` and `enqueue` (and its type parameter); the inbound contract suite asserts the refusal. A stored receipt whose `source` is `emit` (a wake is kept under that source too) reads as before.
- `callback(…)` is retired.
  - Each one is refused where it is written (`MOV_CALLBACK_RETIRED`, an error), naming what replaces it.
    - For a form a person opens: a form from `@lf/forms` (`form = write forms-[:Forms]-> { Title: …, Fields: … }`), its `form.Url` sent, then `await form-[:Submissions]->`.
    - For buttons: `Buttons: [{ Text: …, Value: … }]` on the message, then `await msg-[:Interactions]->`.
  - A callback that takes many answers (`once: false`) becomes a standing listen on the presses, one run per answer, keeping its state in a table; the message shows the listen (`listen to chat-[:Channels]->-[m:Messages WHERE m.Topic == "…"]->-[:Interactions]-> fire f`), and the migration guide shows the whole lunch poll.
  - A callback's `ttl` becomes the program's `race` with a `sleep`.
  - The binding keeps its old type, so a read of its `.id`, its `.url` or its `Called` edge raises nothing more.
  - `listen-fire upgrade` from a 0.12 pin lists each one by file and line, and leaves the pin where it was until each is replaced by hand.
  - `MOV_CALLBACK_NOT_MOVEMENT`, `MOV_CALLBACK_BAD_CONFIG` and `MOV_CALLBACK_PARAM_NOT_VALUE` are raised by nothing; their names are not reused.
  - Why: a callback was a second way for a run to wait, outside the graph. A form and buttons are records on edges, and a run awaits them like any other.
- The host machinery for callbacks went with them.
  - `listen-fire call` exits 2, saying a run waits on a form from `@lf/forms` instead.
  - `/api/cb/<id>` answers any request 410 `{ "outcome": "retired", "message": … }`: a link minted by an earlier release is gone for good.
  - The engine refuses a `callback(…)` that reaches it, as one the checker should have caught.
  - Store modules: `listen-fire` no longer calls `callbacks.*`, `correlations.*` or `records.closeRun`, and `parks.commit` takes no `{ kind: "await" }` park.
  - The SQLite state file drops its `callback` and `await_correlation` tables. `@lf/postgres-store`'s migration 10 drops `lf.callback` and `lf.adapter_await`: run `listen-fire connect @lf/postgres-store` to apply it.
  - Embedders: the host families lose `park.callbacks`, `fireCallbackBody` and the run input's `fire`, and `park.sink.commitAwaitPark` and `park.wake` take a `waitId` only. The Rust embed loses `fire`, `CallbackCall`, `CallbackMint`, `MintedCallback`, `AwaitPark`, and the store's `mint_callback`, `callback_calls`, `commit_await_park` and `wake`.
  - A run parked on a callback under 0.12 cannot resume on 0.13, as no run parked under 0.12 can.
- `listen-fire` no longer wakes a waiting run by key.
  - It calls neither `resolveAwait` nor `wakeKeys`, ignores a `checkInbound` acceptance's `wakeKeys`, and queues no `wake_await` row by key: modules report arrivals (adapter protocol 2.5).
  - The Rust module kit's store slot loses `correlations.*` and `callbacks.*`.
- The engine package's host (`@listen-fire/engine`, `@listen-fire/engine-contracts`) moves to host families version 2, as the Rust embed did.
  - `EngineHost.park.waits` (`mark`, `open`, `arrivals`, `note`) serves a run's waits, and the in-process host passes the waits it is given to the engine. `park.sink.commitAwaitPark` and `park.wake` take a `waitId`. `RunInput.triggerMark` names the arrival log's mark where the delivery that started the run was kept.
  - Gone: `park.callbacks`, `fireCallbackBody`, `CallbackBodyInput` and a host recording's `callbackBody` entry (the recording format is version 3; a version 2 recording still reads unless it records a callback body, which is refused by name); an adapter's `awaitable` capability (`resolveAwait`) and `wakeKeys`, and the remote adapter's forwarding of both. A remote module that offers `awaitKeys` is asked it.
  - The story analysis's body kinds no longer list `callback` (docs/contracts/story-analysis.md).
  - The inbound doors (`answerDelivery`, `answerWake`) hand what a delivery says arrived to the store's `logArrivals`, in place of `enqueueWakes` by key. A delivery's arrivals are logged only once all its receipts are queued: a receipt that cannot be queued fails the delivery (500) with no arrival logged, as `listen-fire` keeps both in one write. The `wake` door takes `{ arrivals }` and refuses `{ keys }` (400, naming adapter protocol 2.5 and `arrivals`), as `listen-fire`'s does. A module's acceptance that names a `reply` is answered with it once the delivery is kept, in place of the door's acknowledgement.
  - Why: a host built on the engine package serves the same contract as `listen-fire`, so a run waits on arrivals there too.
- The engine package's run host (`@listen-fire/engine`'s `public/run-host`) waits on arrivals, as `listen-fire`'s does, and keeps no correlations or callbacks.
  - The store (`RunHostStore`) gains `waits` (`mark`, `log`, `open`, `arrivals`, `note`, `sweep`) and `parks.commit`, which parks a leaf and what wakes it (a timer's row, or the wait parked at its address) in one write. `memoryRunHostStore` keeps them, and passes every case of the waits cases `listen-fire`'s stores pass (`storeWaitsCases` in `public/testing`, over `conformance/store-waits.json`), with the run rows they keep beside it (`RunRowStore`). It also gains `parks.commitSegment` and `parks.owedRaces`, as `listen-fire`'s stores keep them; a park's `teamId` names the tenant a timer's row is queued under.
  - `runParkHost` gives a segment its `park` group: the sink, the run's waits (a note names the leaf the segment resumed and is fenced by its lease) and the wake the engine asks for. `logArrivals` logs what a module reported and queues a `wake_await` row per wait it answers, in the log's one write (`waits.log`); `sweepArrivals` forgets what was logged more than an hour ago that no wait reads, which a product calls on its schedule, as listen-fire's drain does (an embedded host's `tick` does); `wakeWait` re-enters the await a row names, under the run's lease.
  - A race an arm wins is owed durably, as `listen-fire` owes it: the step's end (`parks.commitSegment`) finishes the arm's leaf and queues a `settle_race` row in one write, the drain settles each race the run owes, and the step that settles one discharges its row. A drain that dies between leaves the race to the run's next drain (`drainOwedRaces`, for a `settle_race` row), and a run that owes a race is never complete. `drainRun`, `drainDueTimers` and `wakeWait` take the run's `teamId`. Why: the race was kept only in the drain's memory, so a drain that died before settling it left its run parked for good.
  - A row whose drain lost the run's lease goes back due rather than done, on this host and on `listen-fire`'s: the next holder's lease claim parks the leaf the drain claimed again, and only that row's retry steps it on; a `settle_race` row so lost keeps its race owed. A step that ends its run answers the run's settle (`StepOutcome`'s `settle`), and the drain writes it in the step's end, so a crash never leaves a run parked with nothing left to wake it. `WorkQueue.release` takes the store slot's `why`: a row released because its run was held elsewhere, or because it was never stepped, goes back `busy`, which a store module does not count as an attempt.
  - Gone: the `correlations` family, `CallbackStore`, the callback rules and contract cases, `AwaitKeeper` and `RunHost.keepers`, `RunRecords.closeRun`, `runParkSink`, `queueAwaitWake`, `wakeAwaits` and `drainAwaits`; `engine-contracts`' `callback` vocabulary (`CALLBACK_AWAIT_TYPE`, `CallbackParamSpec`, `CallbackCall`).
  - This host writes each park as the engine makes it, where `listen-fire` holds a segment's parks to its end (host-families.md allows both). A segment that dies after parking one arm of a `parallel` leaves that arm parked, and its resumed leaf is resumed again.
  - The inbound doors' `capture` and `enqueue` are idempotent per receipt: a delivery whose receipts were not all queued is answered 500 and its retry queues each event once (a store keys a receipt on the event's `externalId`). Each receipt is its own write here, so the guarantee beside `listen-fire`'s one write is the order: arrivals are logged only after every receipt is queued.
  - `@listen-fire/embed`'s host takes arrivals (`arrive(tenant, { adapterType, arrivals })`), and a run that awaits a listenable edge parks until one lands; `arrive` steps the arriving tenant's woken runs only. `tick` steps woken runs, due timers and owed races. Where a run stands is its run row in the store's `runHost`, which serves `RunRowStore` too: a park marks its run parked in the park's own write, and the step that ends a run settles it in that step's end; `EmbeddedRun.status` is gone. It needs `@listen-fire/engine` 0.13.0.
- A run a delivery starts waits on its trigger from the moment the delivery is kept, and the arrival log is swept per record.
  - A delivery's runs are minted as it is kept, and each opens the waits its function awaits off its trigger in the same write, reading from the mark before the delivery's arrivals. A reply that lands while the run sits in the queue, or later in the same delivery, answers it. Before, a run counted from when it started, and missed those.
  - A poll of a listenable edge that fires a listen is kept the same way, as a delivery of its own (`listen-fire deliveries` lists it with the source `poll`): its cursor, its arrivals and one queued row for the runs it fires go in one write, and a comment the same page carries answers the run its note starts. Before, a run a poll started read from after the whole page, the runs started inside the poll, and the cursor was saved after them, so a poll that died between was polled again and missed that comment. A poll's runs are judged only against the listens sharing the poll that it fired.
  - What a delivery to `/hooks/<module>` (or `listen-fire run --webhook`) lands for the listens on a traversal is kept as a queued row too, which the request runs and completes; one whose process dies is run by a drain a minute later. Before, a sweep while the request started its runs could forget an arrival they were about to read, and the runs of a request that died were lost.
  - A queued delivery that is retried keeps the runs its first attempt started. Before, the retry dropped their waits and leaves, and they never resumed.
  - Only the trigger's own arrival is kept from answering its run, matched by identity. Before, every arrival of the same delivery was, so a provider that batches a note and a comment on it into one request lost the comment.
  - An arrival is forgotten once no live wait on its record reads it and it is at or below the floor: the lowest mark a running step's lease took, else the latest. Before, every arrival was kept an hour, so a step slower than that could lose one it was about to read. `@listen-fire/embed` holds each step's mark in its process (a run it starts takes no lease), so its `tick` never forgets an arrival a starting run is about to read.
  - An arrival's identity is kept apart from it for the module's re-send window, so a provider's re-send after the arrival was forgotten is still a repeat. A module declares the window (`resendWindowSeconds`, an hour when it declares none; `@lf/stripe` declares three days), and lf.yaml's `resendWindow: { <module>: <duration> }` overrides it.
  - Store modules (a change to the store slot, which a store module must take): `waits.sweep` takes `{ limit, floor? }` and answers `{ swept }` (`floor`: a mark the caller's own steps hold, above which nothing goes); a delivery's `source` may be `poll`; `waits.log` takes `resendWindowMs`; `leases.claim` keeps the arrival mark it was claimed at; `work.completeKey` completes a row its caller ran itself; `inbound.keepDelivery` refuses `waits` sent without `arrivals`; `inbound.keepDelivery` takes the runs' `waits` and answers `arrivalMark`, the mark before the delivery's arrivals (a `fire_event` row's `arrivalMark` was the mark after them); `work.bury` of a `fire_event` row drops the waits of the runs it queued that never started. The Rust module kit's `Store` trait gains the members these need, and `listens.*`, so a store module built on it no longer compiles until it serves them. A Postgres store applies migration 13 (`listen-fire connect @lf/postgres-store`).
  - The engine package's inbound door keeps a delivery in one write: `InboundStore`'s `saveCheckpoint`, `enqueue` and `logArrivals` become `keepDelivery`, which mints the runs and opens their waits. The push store's `logArrivals` becomes `keepArrivals`. Its run host's `sweepArrivals` takes no `now` and may take the marks a host's steps hold (`heldMarks`), and `logArrivals` takes the module's `resendWindowMs`.
- The Telegram and WhatsApp handbook sections, and their `Reply Markup` and `Interactive` field descriptions, teach a url button that opens a form from `@lf/forms`, in place of a callback id on the button.
  - A `callback_data` or reply button's tap reaches no run until those modules report taps as `Interactions`, as Slack does.

### Checks

- A stated landing type names a declared node (`MOV_UNKNOWN_TYPE_NAME`), types only a landing its module leaves untyped (`MOV_LISTEN_SHAPE_MISMATCH`), and the fired parameter must be assignable to it (`MOV_LISTEN_SHAPE_MISMATCH`, `MOV_LISTEN_PARAM_MISMATCH`). A function typed by a node on an untyped landing whose type the listen does not state is refused, naming the annotation to write (`MOV_LISTEN_PARAM_MISMATCH`).
- `MOV_LISTEN_SETTINGS_RETIRED` rewrites a `type` key (`payload: <Payment>`) as the stated landing (`-[:Requests]-><Payment>`), and a listen with no settings (`listen to manual fire f`, `listen to x {}`) as the module's mapped edge. It offers no rewrite whose path would range over an unbounded edge with nothing on a field that bounds it (a keyless email listen).
- Two checks stay warnings in 0.13.0, where earlier notes said this compatibility key would refuse them: a value handed to a plugin outside the type it declares (`MOV_CALL_ARG_TYPE`, as 0.12.10 said), and a text in a list an enum is tested against with `IN` (`MOV_ENUM_UNKNOWN_VALUE`, below). Refusing them is left to a later compatibility key.
- A dot read off a record reads one field, whole; anything past it is refused, where it checked clean and then failed the run with `MOVENG_UNSUPPORTED` ("this read shape … is not supported"). Refused, since no such read could ever run:
  - a name the record lacks, read on past (`n.subject.title`): `MOV_UNKNOWN_PROPERTY`, naming the record's fields and its edges;
  - a text, number or true/false field read on past (`n.Title.length`): `MOV_TEXT_HAS_NO_FIELDS`;
  - any other field read on past (`c.Metadata.crm_id`): the new `MOV_READ_THROUGH_FIELD`, whose remedy is to bind the field first (`metadata = c.Metadata`, then `metadata.crm_id`), which runs.
  - except a field that holds a record (below): `c.Current.Stage` reads on through it, typed by the record's type, once the record is tested present.
- An edge read as a field (`n.Repository`) says it is an edge and shows the walk (`n-[:Repository]->`, or `n-[:Repository]->.Name` for `n.Repository.Name`). A field a record lacks (`MOV_UNKNOWN_PROPERTY`) now lists the record's edges after its fields.
- A text in a list an enum is tested against (`n.Reason IN ["review_request", "mention"]`, or `List.includes([…], n.Reason)`), in a body or in a WHERE inside a parameter's type, is held to the enum as `==` holds one: `MOV_ENUM_UNKNOWN_VALUE`, with a did-you-mean. A warning, since the list's other values still match and a program runs as written; refusing it is left to a later compatibility key.
- A statement word bound as a name (`link = …`, `write = …`, `delete = …`) is refused as "'link' is reserved; pick another name". It was refused before as a malformed statement, naming the arrow it expected.
- A type's address that names no position in the graph is refused where it is written (`MOV_UNKNOWN_POSITION`), saying what was looked for. Against a base with no table "Expenses", `<finance-[e:`Record Change` WHERE e.table == "Expenses"]->>` says `'finance' (base "Finance") has no table "Expenses"`. It checked clean and left the parameter untyped, so a misspelled field read off the event's record (`expense.Amout`) went unchecked too. Refused: a listen on a table that does not exist never fires, so no released program with such an address ran correctly.
- A parameter type whose hop onto records carries a `WHERE` (`<crm-[c:Companies WHERE c.Stage == "Open"]->>`) is typed as those records, since a `WHERE` picks records and does not change what they are. It was untyped, and a read of a field the records lack went unchecked.
- A hop whose `WHERE` the connection's members answer, and that selects none of them, is refused where it is written (`MOV_UNKNOWN_POSITION`), naming the members there are with a did-you-mean: `pipeline-[b:Base WHERE b.Name == "Pipeline Trackr"]->` says `'pipeline' has no Base whose Name is "Pipeline Trackr" — it has: "Pipeline Tracker", "Ops" — did you mean 'Pipeline Tracker'?`. Only `listen-fire check` publishes what such a hop selects (a catalog's `unselected`); a catalog without it checks as before.
- `listen-fire upgrade` from a 0.12 pin warns on each `await` on a record's edge that no `sleep` races (`MOV_AWAIT_MAY_HANG`): one not inside a `race` arm whose sibling arm reaches `await sleep(…)` (directly or through a function it calls) and cannot itself wait forever. A wait in a function is raced when every call of that function is; otherwise it is warned once, at the unraced call where the run comes in, spelling the calls down to the wait (`asked(msg) → pressed(m) → await m-[:Interactions]->`). Under 0.13 such a wait whose record is deleted waits forever, where under 0.12 the code after it was skipped. The warning shows the race to write; there is nothing to rewrite for you, so it never holds the pin.
- No traversal ranges over an edge its module declares unbounded (`bounded: false`, such as every cron schedule or every team's mail). A read, a wait or a listen over one needs a `WHERE` with a filter the module takes on one of its `boundedBy` fields, written `==` or `IN [ … ]` with literals; anything else is refused (`MOV_UNBOUNDED_EDGE`), naming the fields and showing the filter to write: ``'-[:Ticks]->' is unbounded: cron can narrow it only by Schedule written `==` or `IN [ … ]` with literals, and this hop has no WHERE. Narrow it: `-[t:Ticks WHERE t.Schedule == "…"]->` ``. This holds off a record that may be absent, and off one that may be any of several types (each type's edge is checked). Why: the host would otherwise list or poll the whole edge, which no module can serve.
- A hop's `WHERE` is split into its top-level parts (joined by AND) that the module takes and the rest, which is checked on what comes back. A part is taken when it compares one field of the landing with literals, by an operator that field takes, on an edge whose module filters (`native`); an OR of `==` on one field, or an `IN`, is taken when the field takes `in`. A part that compares with a value read off another record or a name the run holds is checked on what comes back, so what is taken is the same on every run. A part that reads an owned field and that the module cannot take is refused (`MOV_FILTER_NOT_TAKEN`), including one comparing it with something other than a literal, as are two `==` that give one owned field two different literals. The messages a read's `WHERE` already got (`MOV_HOP_FILTER_UNSUPPORTED`, `MOV_HOP_FILTER_RESIDUAL`, `MOV_HOP_FILTER_ENGINE`) are unchanged.
- A field of an owned kind (a scalar only its module evaluates, such as a cron schedule) is typed as that scalar, not as text: it compares and fits as text, and it is named by its scalar in messages (`Cron`). A text literal compared with one or written into one is checked as its module would (`MOV_OWNED_VALUE_INVALID`): a `Cron` is a five-field schedule, a `Zone` a time zone, any other the module's `allowPattern`. An allow pattern may now hold groups (`^[a-z0-9]+(-[a-z0-9]+)*$`), where before such a pattern checked nothing. This holds for an open enum's pattern too: a literal that fails a grouped pattern now gets `MOV_VALUE_UNLISTED`, a warning, where it got nothing.
- A read along a root collection its module only writes to or only announces on (`readable: false`, such as the example CRM's `Company`) is refused where it is written (`MOV_COLLECTION_NOT_READABLE`), saying it can be written to or listened to but not read. It checked clean and failed when the run asked the module to list it. A wait on a collection its module announces on is not a read.
- A listen on a traversal (`listen to x-[…]-> fire f`) is checked as a wait is, and refused where the host could not watch it:
  - its last edge must be one its module announces arrivals on (`MOV_LISTEN_EDGE_NOT_LISTENABLE`, naming one beside it that is), and every hop before it one its module lists (`MOV_LISTEN_HOP_NOT_ITERABLE`);
  - its `WHERE`s read only its own hops and literals (`MOV_LISTEN_IMPURE_WHERE`, naming what else is read: a name the run holds, `AI`, or a walk, inside `EXISTS` or not), since nothing from a run is there to read;
  - a filter on a hop before the last that what arrives does not carry, on a hop not cheap to list, is refused (`MOV_LISTEN_UNWATCHABLE`), with the way out: filter on what arrives, or wait on one record in a run;
  - what lands on its last edge must be assignable to the fired function's parameter, as an argument is to a parameter (`MOV_LISTEN_PARAM_MISMATCH`): a parameter wider than the landing (no filter) is accepted.
  - a hop that lands on one of several record types (a union), through it or onto it, is refused (`MOV_LISTEN_UNION_HOP`): what arrives is told apart by the one record type each hop lands on, so such a listen checked clean and never fired;
  - a filter judged on each arrival that reads an earlier hop the arrival does not carry is refused (`MOV_LISTEN_UNWATCHABLE`): the judge has only what arrives, so every arrival was undecided;
  - a window measured from now (`WITHIN`) on a hop the host lists to find what to watch is refused (`MOV_LISTEN_UNWATCHABLE`): that hop is judged again only when it is listed again, so a record that aged out of the window kept firing. On what arrives, or on a hop the arrival carries, it is judged with the time of the arrival;
  - a listen that has no plan says why where it is written: one on a connection the catalog does not describe is `MOV_EVENT_UNDESCRIBED`. A listen that checks clean is always watched;
  - what its module cannot filter on a hop judged on each arrival is checked by the judge and fetches nothing, so it is no longer told it would fetch every record (`MOV_HOP_FILTER_UNSUPPORTED`, `MOV_HOP_FILTER_RESIDUAL`).
- One walk names each of its hops once: `-[c:Channels]->-[c:Messages]->` is refused (`MOV_HOP_ALIAS_REPEATED`), on a listen, a block or a walk inside an expression. A later read of `c` meant the nearest hop to the checker and the first to a listen's judge, so such a listen checked clean and never fired.
- In a run, a hop's `WHERE` or `ORDER BY` that reads an earlier hop of the same walk (`at-[t:Tables]->-[c:History WHERE c.Id == t.Name]->`) is refused (`MOV_HOP_READS_EARLIER_HOP`): it checked clean and failed the run, since a run's walk binds a hop's alias only in the block it opens. Open a block on the earlier hop and walk on from it inside (`at-[t:Tables]-> { t-[c:History WHERE c.Id == t.Name]-> { … } }`). A listen's hops may read earlier hops: the host lists them with each one named.
- A wait off a name that may hold no record (`d = only(…)`, then `await new d-[:Notes]->`) is refused (`MOV_ABSENT_REQUIRED`), as a block's walk off one is: it checked clean and failed the run at the wait. Guard it with `if (d != null) { … }`.
- The settings form's `pollIntervalSeconds` is no longer respelled `every:`: the settings listen is retired whole, and `MOV_LISTEN_SETTINGS_RETIRED` says the module sets the interval.
- A settings listen (`listen to gh { events: ["mention"] } fire f`) is retired in 0.13.0 for a traversal ending on the edge its events arrive on (`MOV_LISTEN_SETTINGS_RETIRED`), because a listen's settings were a second, unchecked way to say what a `WHERE` on that edge says.
  - Where its module declares how its settings map (`listenSettingsBecome`), the diagnostic carries the rewrite: `listen to gh-[n:Notifications WHERE n.Reason IN ["mention"]]-> fire f`, and the fired function's parameter typed as the 0.12 record retyped as the landing (`<gh-[:Notifications]->>`). A hop the connection is positioned on (an Airtable `base`) is left out.
  - `listen-fire upgrade` from a 0.12 pin applies it. With `suppress_self: true` or `every` the rewrite changes meaning, so it is listed and applied only by `upgrade --all`: a two-way sync's own echo now runs once more and finds nothing to change, and the module sets the poll interval (set `pollEvery` for the connection in lf.yaml).
  - A key the listen leaves out is compared with what leaving it out meant, where the module says so (`absent`; an inbox listen with no key heard the box's own mail, `e.Key == ""`). A module may also say its 0.12 keys were compared lowercased (`lowercase`), and the rewrite writes them so.
  - A key the module does not map, a value that is not a literal, a listen whose settings name nothing that bounds an unbounded edge, or a literal the field's owned scalar refuses has no rewrite and holds the pin until the listen is rewritten by hand; the message says which, and names the field that bounds the edge (`e.Key == "…"`).
  - It is an error under every pin. A file pinned to `0.13` that still holds one is rewritten by `listen-fire upgrade` as one pinned to `0.12` is.
- A `race` or `all` slot holds the record its arm returns, typed as that record: a read of a field it lacks is refused (`MOV_UNKNOWN_PROPERTY`), and a comparison is held to the field's type. The slot was untyped, so `r[0].Missing` and `r[0].Note == 1` checked clean, and failed or misread at run.

### Fixed

- A polled listen first polled by `listen-fire run --poll` is polled by every drain and by `serve` after it. Before, `run --poll` kept the listen's checkpoint without queueing its poll, and the drains took the checkpoint to mean the poll was queued, so the listen was never polled again, silently. The same holds for a shared poll of a listenable edge, and on a Postgres store a poll whose listens left and came back is armed again. An edge that declares `cursor: false` fires only what is new on the poll after its arming poll, not everything it listed before (the arming poll keeps a receipt for each listen and record it saw; an edge with a cursor keeps none, as its cursor holds the backlog back).
- A module with no install (no `module:`-only entry and no hand-written one) no longer takes the fields of a user's credential for it as its install's (the secret that signs its calls). `listen-fire` took the first entry naming the module when it had no install, which could be a person's own credential.
- `listen-fire connect` printed "installed <module> as externals/<name>" before the setup had written anything, so a setup that then failed (a missing answer) had said "installed" and removed the folder. It says so once the entry is written.
- `listen-fire check` with a credential Airtable refuses (a placeholder token) fails at once, where it hung for over two minutes saying nothing: `@lf/airtable` retried the refusal as if it were transient (its own changelog has the rest).
- A credential a module says the provider refused (`credential_refused`) whose refresh then fails is reported with both: what the module said and why the refresh failed (`credential "my_airtable" was refused — module "airtable" says: … — and refreshing it failed: the credential holds no refresh_token`), where only the refresh's failure was. A `check` that cannot read an external's schema names the external and the credential.
- `listen-fire check` warns on a position that names nothing the connection can see (`connect airtable using my_airtable { base: "Finance" }`: `MOV_CONSTRUCT_UNKNOWN_OPTION`, listing the bases there are), as the platform does. It said nothing, and the module quietly treated the connection as unpositioned.
- When the module fails a walk that `listen-fire` makes to type a signature's event address (a table's fields, or the tables a listen may name), the check fails and names the external and the walk, as a failed describe does. The failure was swallowed and the parameter left untyped.
- `listen-fire check` narrows a hop by its `WHERE`, as the hosted product does: `only(pipeline-[b:Base WHERE b.Name == "Pipeline Tracker"]->)` is that one base, its tables its edges, so `write base-[:Companies]-> { … }` checks against the Companies table's fields. It was refused as `MOV_LINKED_UNKNOWN_EDGE` ("pipeline.Base has no edge 'Companies'"), though Airtable's authoring hints say to reach a base this way. The WHERE is evaluated over the members the connection's walk hands over, the member it selects is walked to, and the tables its edges land on are walked to as well. A walk the module fails while narrowing fails the check, naming the external.
- A write off a record a hop's `WHERE` chose runs where it checked: `write base-[:Companies]-> { … }` off `only(pipeline-[b:Base WHERE b.Name == "Pipeline Tracker"]->)` creates the row in that base's Companies table. It checked, then failed at run with `MOVENG_RUNTIME: cannot infer the written type for edge 'Companies'`, because the record carries only its type (`Base`) and the run looked the edge up there. The check now hands the run the type it resolved the write to create (a `writtenType` stamp), so the two agree; `-[:Companies]-><Companies>` is no longer needed.

## [0.12.13] - 2026-10-29

A patch release of the 0.12 line: it reads the same pins as 0.12.0 (every `0.12.x`) and breaks no program an author wrote. The command is renamed to `listen-fire`, and two modules arrive: `@lf/github` and `@lf/stripe`.

### Changed

- **The command is now `listen-fire`, formerly `lf`.** `lf` is also a popular terminal file manager, which owns `lf` on Homebrew core, so the two collided on a PATH and in what people and models take `lf` to mean. `listen-fire` matches the crate (`cargo install listen-fire`), the domain and the Homebrew tap. Only the binary's name changed: every subcommand and flag is the same (`listen-fire check`, `listen-fire run`, `listen-fire runs show`). No `lf` alias ships.
  - Unchanged, so every saved project and program runs as it is: module names in movement source (`@lf/stripe`), the project file `lf.yaml` and the `.lf/` state folder, the `LF_*` environment variables, the release tags (`lf-v<version>`), the bundled modules' folder (`share/lf/modules`), the Postgres store's `lf` schema, and the crate and package names.
  - To move over: install again (the install script, Homebrew, or `cargo install listen-fire`), then delete the old `lf` where the earlier install put it: `~/.local/bin/lf` for the install script, `<prefix>/bin/lf` for `scripts/dist/install.sh`. Both scripts print a one-line note when they find an `lf` that an earlier install of theirs left; they never delete it.
  - Rename `lf` in scripts, CI jobs, cron entries and container commands. In Zed, the language server's settings key is now `lsp.listen-fire`.
  - A release archive carries `bin/listen-fire`. The install scripts refuse an archive from before the rename, which carries `bin/lf`.
  - The Homebrew formula is now `listen-fire` (`brew install listen-fire/tap/listen-fire`), no longer `lf`.

### Added

- New module `@lf/github`: your GitHub notifications, repositories, pull requests and issues.
  - A listen on `Notification` fires once per notification thread that is new or has changed since the last poll (review requests, mentions, assignments). `events` selects GitHub's reasons, and `listen-fire check` refuses one GitHub never sends. The first poll delivers nothing.
  - Polls are conditional, so an unchanged feed is a 304 that costs no quota, and never sooner than GitHub's `X-Poll-Interval`.
  - A notification leads to the pull request or issue it is about (`Pull Request`, `Issue`). A repository holds its `Pull Requests` and `Issues`; each holds its `Comments` and `Labels`. Field names are GitHub's.
  - Writes: a comment (`write pr-[:Comments]-> { Body: "…" }`) and a label (`write issue-[:Labels]-> { Name: "…" }`).
  - The credential is a personal access token. The notifications feed needs a classic one; GitHub serves it to no other kind.
- New module `@lf/stripe`: Stripe's events, and your customers, invoices and subscriptions. Read-only.
  - A listen on `Event` fires once per Stripe event delivered to the connection's URL (`/hooks/stripe/<credential>`) and signed by the endpoint's secret. A retry of the same event runs once. `events` selects Stripe's event types (the invoice, subscription and customer events), and `listen-fire check` refuses one Stripe never sends.
  - An event leads to the object it is about, typed: `Invoice`, `Subscription` or `Customer`. No hand-declared event node, no `data.object` to dig into.
  - Every amount is in major units of its `Currency`, by Stripe's own zero-decimal and three-decimal lists: 19.99 for 1999 cents, 500 for ¥500. ``Currency.formatFigure(inv.`Amount Due`, inv.Currency)`` is right for every currency.
  - Customers, invoices and subscriptions are joined by edges. `Email` on customers and `Status` on invoices and subscriptions reach Stripe.
  - The credential is an API key (a restricted read-only key is enough) and the webhook endpoint's signing secret.
- `@lf/webhook`'s `stripe` scheme and `@lf/stripe` check Stripe's signature with one shared check in module-kit. Nothing changes for a webhook connection.

## [0.12.12] - 2026-10-27

A patch release of the 0.12 line: it reads the same pins as 0.12.0 (every `0.12.x`) and breaks no program an author wrote. It fixes `lf serve` never becoming ready with an MCP connection imported, a regression in 0.12.11.

### Fixed

- `lf serve` and `lf serve --doors-only` become ready with an `@lf/mcp` connection imported (or any module that declares `hostLimits`). In 0.12.11 they printed nothing and never became ready: the module asked lf's limits door while lf described its connection at startup, and serve answered no request until that describe returned. Serve now answers the limits door from the moment it binds its port; every other request still waits until serve is ready. `lf run` and `lf drain` were not affected.

## [0.12.11] - 2026-10-27

A patch release of the 0.12 line: it reads the same pins as 0.12.0 (every `0.12.x`) and breaks no program an author wrote. It adds `lf runs rerun`, keeps a failed run's writes, and makes MCP connections retry.

### lf

- **`lf runs rerun <run-id>` runs a failed run again.** The rerun is the same run's next attempt, not a new run. It uses the event (or manual text) the run ran on, and the movement as the project holds it now, so a fix to the movement takes effect. It runs from the start. `lf runs show` lists every attempt with its status, times, writes and error; the run's status is its latest attempt's. Before this, an agent woken by a failure replayed the delivery, which made a new run every time (`lf deliveries replay` is unchanged, and its help now points here).
  - Only a run whose latest attempt failed is rerun. A succeeded, running or parked run is refused by name (`run <id> succeeded on attempt 2; nothing to rerun`), so a second rerun after one that succeeded sends nothing twice.
  - A failed attempt that committed writes before it failed is refused unless `--force`; the refusal lists each write (target and action).
  - A rerun holds the run's lease: of two at once, one runs and the other is refused. `--json` and exit codes as `lf run` (1 for a refusal or a failed attempt).
- **A failed run keeps the writes it made.** Its outcome (`lf runs show`'s `writes` and `writeRecords`) used to be replaced by the error alone; a write the run made before it failed, and one made by the segment that failed, are now listed. `@lf/postgres-store` now keeps `writeRecords` too (migration 8).
- **Store slot.** `runs.rerun { runId, input, at, fence }` starts a failed run's next attempt as one fenced write; a run row may answer `attempt` and `attempts`; `records.markFailed` keeps the writes in the run's outcome. A store module without `runs.rerun` still works, except for `lf runs rerun`, which fails with the module's "method not implemented" (docs/contracts/store-slot.md). The platform's store module needs `runs.rerun` (and run rows that answer `attempt` and `attempts`) before `lf runs rerun` works against it.

### Connectors

- **An MCP connection retries a request that failed in passing.** A 429, a 5xx or a network error is retried with exponential backoff and jitter (four attempts, at most 20 seconds of waiting), and a server's `Retry-After` is honoured. Reads (`initialize`, `tools/list` and tools marked read only) are retried on all of these. A tool that changes things is retried only where nothing can have happened: a 429, a 503 that carries `Retry-After`, or a connection refused or not found. A 401 or 403 names the credential. The connection declares that it reports throttles to the host, so every instance of the module slows down together.
- **`retryingFetch` in `@listen-fire/module-kit`** wraps a module's `ctx.fetch` with the same backoff for any module to adopt. The limits door now treats a 503 with a usable `Retry-After` as a throttle too (it was a 429 only), and a module that declares `hostLimits: true` without any `limits` of its own now has it kept (it was dropped silently). The `listen-fire-module-kit` crate's store table now serves `runs.rerun`, so a store module written in Rust can serve `lf runs rerun`.
- **The Gmail handbook** says "listen for both" where it said "ask for both" (`@listen-fire/gmail` 0.12.9); the assembled handbook keeps the word "ask" for approvals.

## [0.12.10] - 2026-10-27

A patch release of the 0.12 line: it reads the same pins as 0.12.0 (every `0.12.x`) and breaks no program an author wrote. Two new checks are warnings for every 0.12 pin and wait for the next compatibility key (0.13) to refuse: a value handed to a plugin outside the type it declares, and a plugin value outside its declared type at run time. The new refusals reject only text no released program could run correctly, or keys new in this release.

### Connectors

- **Airtable fires on one field's change.** A listen can name a field and the value it becomes (`field: "Stage", becomes: "Interview"`), and then fires only on that change. The fired movement's signature names the table (`function f(change: <hiring-[e:`Record Change` WHERE e.table == "tbl…"]->>)`); then the event's `Record` and `Old Record` are the table's rows, typed like the table (a select as its enum), and `Changed Fields` names what changed. `lf check` refuses `field` or `becomes` when the signature names no table, since nothing then describes the row (`MOV_LISTEN_BAD_CONFIG`, showing the signature to write). Webhooks created from now on ask for previous values and every field's current value, so `Record` is the whole row and a row's id reads as `Id`; an older webhook is registered anew the next time `lf serve` starts.
- **A new module, `@lf/webhook`,** takes incoming webhooks from any sender (Stripe, a form service, your own app). Each connection is one URL, `/hooks/webhook/<credential>`, which `lf serve` prints when it starts. The credential holds the signing scheme (`stripe`, `hmac-sha256` or `none`) and its secret; an unsigned, mis-signed or stale delivery is answered 401, and a retried one runs once. A listen can declare what its events are as a node the program declares (`listen to stripe { payload: <Payment> } fire \`Payment Failed\``): the movement's parameter and its reads are checked against that node, and under `lf` a delivery that fits no listen is answered 400 `payload_mismatch`.
- **`@lf/mcp` read tools** mark their required arguments as fields a read must pin in its `WHERE`, so `lf check` refuses a read that leaves one out (`MOV_HOP_PIN_REQUIRED`) rather than the run failing. Any describe may mark a field `pinned: true`; no other module does yet.
- **Gmail and Drive.** Gmail keeps drafts (opt-in at sign-in, under a second credential), and a listen can fire when a label is added to a message. Drive can copy a file into a folder. Their own `CHANGELOG.md` files have the detail.
- **WhatsApp** states who reaches a listen on either host: anyone, on the project's own number under `lf`; linked phones only, on the shared number.

### Embedding

An embedder's host is one call: `createEmbeddedHost`, in the new package `@listen-fire/embed`. It connects each tenant's modules over that tenant's own credentials, checks and keeps its movements, routes an event from the embedder's product to every listen that hears it (by connection, as `lf` routes), and steps on runs that sleep at each `tick`. The example SaaS's host integration went from 512 lines to 238. The routing rule is public in the engine (`listenerHearsDelivery`, `public/inbound`) and held to `lf`'s by a shared table of cases. A new package, `@listen-fire/authoring-mcp`, serves the tools an agent uses to write, check, save and run movements over MCP, for one tenant of the host that mounts it. See docs/embedding.md.

### Checks

- A value handed to a plugin is compared with the type the plugin declares for it: `fetchUrl(5)`, or a text where a list is taken, is a `MOV_CALL_ARG_TYPE` warning. A text naming none of a plugin's options is refused (`MOV_ENUM_UNKNOWN_VALUE`), as it already is for a function's parameter.
- A plugin's plain value reaches the program in the type it declares (a number as a number, a list as a list), where every value but a file arrived as text. A value outside the declared type is bound as its text, as before, and the run notes it.
- An unknown enum value is refused in two more places (`MOV_ENUM_UNKNOWN_VALUE`): each text in a list written into a list of enum (an Airtable multiple select), and a comparison inside a parameter type's `WHERE`. Such a program was writing or matching a value the field cannot hold.

### lf

- `lf` types a connection that names a position (`connect airtable using acme { base: "CRM" }`): the module's `positionArgs` reach the catalog and every call, so a base's tables are checked under `lf` as on the platform. A movement whose signature names its event's table reads that table's fields on the event, typed.
- A polled listen on a positioned connection polls in that position, under a checkpoint of its own. A webhook's scope takes what the listen leaves out from its connection's position: `listen to hiring { table: "tbl…" }` on a connection to base Hiring registers its webhook for that base, where it registered none.
- `lf credential add` for a plugin module prints the plugin import instead of an adapter's `connect … using …`.

### Protocol 2.4, and the minor a module states

Adapter protocol 2.4 lets a source whose event subscriptions lapse say when (`expiresAt` from `ensureEventSubscription`) and list `refreshEventSubscription`. `lf` refreshes each such webhook a day before it lapses: `lf serve` on its tick, `lf drain` where a deployment scales to zero. A failed refresh is printed once and retried in 15 minutes; a webhook that lapsed while nothing ran is registered anew. `@lf/airtable` lists the method, so a quiet table's webhook no longer lapses after 7 days; an older `lf` reads `@lf/airtable` as before.

A module's stated protocol minor is now what it needs its host to speak: what its author declares, else 0. The kits no longer raise it for the methods a module offers, since a host calls only the methods it speaks and checks for a method by name. Before, a store module offering `work.enqueueIfAbsent` stated 2.2 and an older host refused it for nothing; it now states 2.0. `lf --version` reads `adapter protocol 2.0–2.4`.

### Fixes from running `lf` on real projects

- A file a module owns (a Gmail attachment) can be read by an extraction or `File.read`: `lf` redeems it through the module, as a write already did. Before, the extraction saw nothing.
- A write to the movement's event parameter (`write company { … }`) updates the record the event fired on. It checked clean but failed every run.
- A field read off a name bound to a walk reads the records the walk landed on: after `row = change-[:Record]->`, `row.Stage` is the Stage, where it read as empty.
- `lf runs show --json` shows when a run finished (`finishedAt`) and lists its writes (`writeRecords`); `writes` counts every entry into the run, where a resume reset it.
- `lf` prints a line when a polled listen's first poll arms it (`gmail: inbox:invoice armed; it fires on changes from now`).
- A run's trace names each model call's `tier`, `model` and `effort`, so `quick` and `careful`, which share a model, read differently.
- An event that matches none of its module's event types (no `tag`, and no type's `match` fits its payload) names no record. When such an event's run fails, `lf run --event` now says so, naming the types' tags. The example project's `events/company_created.json` carries its `tag`.

## [0.12.9] - 2026-10-26

A patch release of the 0.12 line: it reads the same pins as 0.12.0 (every `0.12.x`) and breaks no program an author wrote. Two behaviours change for an existing project under `lf`, both from routing inbound events by connection:

- A webhook `lf serve` registers may move: it is now registered as the credential the listen's own `using` names, where it was the first credential for every connection. The old webhook is removed when no listen uses its credential.
- A delivery to a path with no credential (`/hooks/<external>`) now reaches the listens of the first hand-written credential only; `/hooks/<external>/<credential>` reaches that connection's listens, and the module's own install door still reaches every listen.

MCP servers connect as adapters: tools are typed per server and `lf` describes each connection as itself. Inbound events route by connection, each connection registering its own webhook. `lf connect` asks for an OAuth app only when no token alternative exists.

- `lf` types each connection of a module by its own schema: it describes the module once per credential the movement files import (`lf check` costs one describe per connection), as the hosted product does. A credential no file imports is not described, so a server it names that is down fails no check. Before, every connection was typed by the first credential's schema, so two workspaces (or two servers) of one module shared one set of types, and a field only one of them has could pass `lf check` on the other.
- A new bundled module, `@lf/mcp`, connects any remote MCP server over streamable HTTP: each connection names its server and signs in with a token or OAuth, and its tools become types that `lf check` checks (a tool that changes things is written, a read-only tool is read with its arguments pinned by the `WHERE`). See `modules/mcp/README.md`.
- `lf connect` no longer demands an OAuth app from a module whose users may sign in with a token instead (`@lf/attio`, `@lf/mcp`): it asks, no by default, and `--yes` sets none up unless the OAuth endpoints are given. `lf credential add` of the OAuth credential then says how to set the app up.
- Two connections of one module under `lf` (`a = connect attio using AttioA`, `b = connect attio using AttioB`) no longer share inbound events. Before, a delivery to either connection's door ran both connections' listens, and `lf serve` registered one webhook, as the first credential, for every connection's events. Now a delivery to a connection's door runs only the listens whose construction names that credential (or names none), `lf serve` registers a webhook per connection, as that connection, for its own listens' events, and a polled listen polls as its own connection. A delivery to the module's install (one door serving every connection) still reaches every listen. With two webhooks, `lf serve` names each as `<module> as <credential>:` in its lines.

## [0.12.8] - 2026-10-26

A patch release of the 0.12 line: it reads the same pins as 0.12.0 (every `0.12.x`) and breaks no program an author wrote.

- A polled listen with `events` runs again under `lf`: a polled source now labels each event with its kind (`eventType`, adapter protocol 2.3), and `lf` narrows by it as it does a pushed event. The bundled Gmail, Evertrace, Dealroom and Granola modules label theirs. An event from an older module with no label still reaches the listen that polled it, and `lf` prints once per module: `<module>: a polled event carries no eventType; …`. Before, every such event was dropped silently.
- A poll now names its listener by the listen's pipeline, `listen:<file>:<movement>` (`movementId`), so a source can tell a listener from a same-named movement in another file.
- `LF_SECRET__<ENTRY>__MODULE=<module>` makes an entry from the environment that module's install, as `module:` does in the secrets file: a separately run adapter's key can come from the environment alone, and its connection needs no `using`. `LF_SECRET__<ENTRY>__EXTERNAL` is unchanged.

## [0.12.7] - 2026-10-26

A patch release of the 0.12 line: it reads the same pins as 0.12.0 (every `0.12.x`) and breaks no program an author wrote.

- A module served under `lf` keeps its run's per-run caches, as it does in process: each call is answered inside the run scope the run names, so a module's read memo and call ceiling work under `lf` (the Affinity module's saving under `lf` is the larger one; see `@listen-fire/affinity`'s own `CHANGELOG.md` for the call counts). `serve-module` says on stderr, once at start, when the process holds more than one copy of the run scope, since a module on a different copy than the kit's would silently have no run cache.
- A hop whose WHERE pins a list reads that list's own columns under `lf`: `` org-[le:`List Entries` WHERE le.`listName` == "Master Deals List"]-> { return le.`Deal Created` } `` checks and runs, where `lf` refused `Deal Created` (it read only what every list has). The member a literal picks is the one the module's write already names for that value, so no module changes. The list's columns read in the body and in the WHERE's other conjuncts, in either order, and an entry of another list is dropped before any of its fields is read. A literal no list has stays the `listName` enum's refusal; a hop with no literal, or a host's own narrowing (the hosted platform's), works as before.

## [0.12.6] - 2026-10-25

A patch release of the 0.12 line: it reads the same pins as 0.12.0 (every `0.12.x`) and breaks no program an author wrote. It is the last release in which every package moves together. From now on modules release on their own versions: a module's contract with `lf` is the adapter protocol minor its manifest states, and its imports of the core are wide peers (`>=0.12.0 <1.0.0`). `lf --version` lists the modules bundled beside it. **For slot module authors:** lf now reads a slot module's manifest before anything else it asks, so a slot module must answer `manifest` first (one served by the module kit or by `lf`'s own slot server already does).

- **Adapter protocol 2.N.** A module's manifest states the minor of adapter protocol 2 it uses, `protocolMinor`, beside `protocolVersion: 2`. The module kits (TypeScript and Rust) and the slot servers compute it from the methods the manifest lists: 2.1 is a `<slot>.watch` method, 2.2 is `work.enqueueIfAbsent`; an author may raise it, never lower it. `lf` and the engine speak 2.0 to 2.2 and refuse a module outside that range by name, naming its package and version when found, what it speaks and what to upgrade; a core module's manifest is now read and checked too, before any other method it is asked: as `lf drain` (and `lf serve --doors-only`) opens for the modules it starts up front, before any work is claimed, and at the first call otherwise. A module stating no minor (every one published up to 0.12.5) is read as 2.0 and loads as before, and an `lf` up to 0.12.5 ignores the field. The refusals of a movements module without `movements.watch` and of a store module without `work.enqueueIfAbsent` now name the minor that added the method. See the protocol's [Versioning](docs/contracts/adapter-protocol.md#versioning).

- `lf --version` prints `lf <version>`, then the adapter protocol range it speaks (`adapter protocol 2.0–2.2`), then the modules bundled beside it with their versions (the bundle's `VERSIONS` file). Modules release on versions of their own, so the binary's version no longer says what the bundle carries.

## [0.12.5] - 2026-10-25

A patch release of the 0.12 line: it reads the same pins as 0.12.0 (every `0.12.x`) and breaks no program an author wrote. Operators: `lf drain` starts every module, the core modules included, as it opens and keeps them up; `lf serve --doors-only` starts only what its doors call; webhook registrations follow movement edits without a restart; a module no movement imports any more stops; a refresh is faster. **Breaking for store module authors:** every store module must answer `work.enqueueIfAbsent` (one conditional insert); arming a polled listen fails naming the method otherwise. The platform's store implements it in its matching release.

- Several `lf drain` workers started at once (a job fleet from zero) poll a polled listen once: arming its standing work row is now one conditional write, so a worker's arm never moves the due time of the row another worker holds, which made that listen be polled again at once. **For store module authors:** the store slot has a new method, `work.enqueueIfAbsent` (insert when no row has the key, else leave the row as it is; answers whether it queued), which lf's SQLite and Postgres stores and the module kit's `Store` trait implement and the store contract cases check. A store module that does not answer it fails a polled listen's arm by name.
- `lf drain` starts the slot modules `lf.yaml`'s `core:` fills with a process of its own (models, ocr, limiter, wake, files, loop guard, judge) as it opens, together with the movements' modules, and keeps them up until it exits; `lf serve --doors-only` starts only the ones a door calls (the limiter and the wake), never models or ocr. A limiter module now opens on its first call rather than before anything else starts. With three such modules beside three adapters: a fresh drain's first run went from 2.5 s to 1.5 s, and doors-only no longer starts the wake module inside the first delivery.
- A refresh under `lf serve` or `lf drain` reads again only the files whose text changed: each file's parse and listens are kept while its text is, and only the check runs over the whole set (imports link across files). A run starts from a copy of its file's parse, kept for the process (the engine's `keep_parses`, 128 files), rather than parsing it again. On a 200-file set, a refresh after one file changed went from 450 ms to 245 ms (the rest is the whole-set check), and a run's parse from 0.35 ms to a 0.08 ms copy.
- An edit under a running `lf serve` or `lf drain` that leaves a module imported by no movement now stops that module's process, once the runs that began before the edit are done with it (`movements: dropped <external>, which no file imports now`). A module a set that does not check started is stopped with it. Before, a refresh only ever started modules. A first-party module, which shares one process with the others, is left out of that process's next start instead.
- A module's webhook registration follows an edit under a running `lf serve`: when a refresh changes the events a module's listens name, lf registers the webhook for them (changed in place where the module can), and removes it once no listen needs it, as `lf serve`'s start does. Before, the refresh only printed that the registration would change at the next restart. A registration that fails is printed once per message and tried again at the next change.
- `lf drain` starts every module its movements import together as it opens, before it claims any work, and keeps them up until it exits: a run no longer waits on a module's start, and the idle stop (`moduleIdleTimeout`) no longer stops a module mid-drain. Every command's open starts the modules together rather than one after another (three modules that each take a second to start: the first run of a fresh `lf drain` went from 3.4 s to 2.0 s).

## [0.12.4] - 2026-10-25

A patch release of the 0.12 line: it reads the same pins as 0.12.0 (every `0.12.x`) and breaks no program an author wrote. Operators: it updates two dependencies past security advisories. Rust embedders: it makes one trait method required, below.

- **Security.** `body-parser` (1.x) is pinned to 1.20.9 or later and `zod` (4.x) to 4.6.7 or later, past their October advisories. Under zod 4.6 an object field typed "any value" (`z.unknown()`) no longer accepts an absent key, so the wire contracts that carry such fields (the protocol, events, expressions, recordings, the run store) now mark them optional, as they always behaved. Nothing on the wire changes.
- **For embedders, a breaking change to the Rust embedding API (an API change, not a language change; within 0.12).** `embed::Store` now requires `save_source` and `load_source`, which keep a library's text under its hash and read it back. Before, they had a default that refused, so an embedder whose run linked a library and then parked failed at park time with "park.sources.save not served". A `Store` that omits them no longer compiles (error E0046 names the missing method); implement both over the same place the store keeps its parks. The TypeScript `RunHostStore` already required its `sources`.
- The story analysis carries an extraction field's type as data: an optional `fieldType` beside `type` on each `StoryExtractNode` field (the catalog's own spelling of the type; a borrowed field path resolved to its declared type; null where nothing resolved). Additive, the analysis stays at version 1.
- The engine's timezone conversion test skips its zone cases when the running Node's tzdata is older than the fixture's (recorded under tzdata 2026e); the other cases still run. A test-only change.

## [0.12.3] - 2026-10-23

A patch release of the 0.12 line: it reads the same pins as 0.12.0 (every `0.12.x`) and breaks no program an author wrote. Operators: the first change below fixes a write that could reach the wrong workspace.

- A record a library movement returns keeps the system it was read from, and a write on it in the caller (a linked write under it, or an update of it) goes through the connection the library read it with, whatever either file calls its connection, including when the library uses a different credential. Before, such a write failed ("a linked write's parent — the system 'ch' came from can't be determined"); and when the caller reused the library's connection name with another credential, the write went through the caller's connection, to the wrong workspace. A park carries the connection's identity (optional: parks written by earlier releases resume as before).
- Upgrading a movement that imports a library no longer applies the library's fixes to it: a diagnostic surfaced at the import line carries no fix, since its edits were in the library's text and corrupted the importer. The library's own check still offers them.
- The extraction keyword's upgrade rewrite keeps a type name's backticks (`<`Pass Reason`>` stays so), where it wrote `<Pass Reason>`, which does not parse.

## [0.12.2] - 2026-10-23

A patch release of the 0.12 line: it reads the same pins as 0.12.0 (every `0.12.x`) and breaks no program an author wrote. Two operator-facing changes need an action, both below.

- `lf serve` and `lf drain` (without `--until-idle`) see a changed, added or removed movement within about a second, from the movements slot's change events instead of a 5 s timer. The folder module uses the OS file watcher. `LF_MOVEMENTS_REFRESH_MS` is now only the pause after a module that answers at once with no events (at least 100 ms). `lf drain --until-idle` no longer refreshes, and one-shot commands are unchanged.
- **Module authors:** every movements module must answer `movements.watch` (`{ cursor?, waitMs }` to `{ cursor, events }` or `{ resync: true }`, held up to 30 s, answering early when its platform's request timeout is shorter). `lf serve` and `lf drain` refuse a module whose manifest lacks it, by name. New conformance cases, `movementsWatchRemovalCase` and `movementsWatchCapCase` in `module-wire`; the generic shape is in the adapter protocol's "Watching for changes".
- `@lf/attio` accepts a static access token as a second credential, `attio_token` (fields `accessToken` and an optional `baseUrl`), beside the OAuth sign-in `attio`. A connection uses one; `lf credential add --module attio <name>` now needs `--credential attio` or `--credential attio_token`. See `modules/attio/README.md`.
- The adapter protocol names one watch shape for every slot, `<slot>.watch` (`{ cursor?, waitMs }` to `{ cursor, events }` or `{ resync: true }`), `movements.watch` being the first slot to use it ("Watching for changes" in the adapter protocol).

## [0.12.1] - 2026-10-23

A patch release of the 0.12 line: it reads the same pins as 0.12.0 (every `0.12.x`) and breaks nothing an author or operator wrote.

- New module `@listen-fire/wake-cloud-tasks` fills the wake slot on Google Cloud Tasks: each wake becomes a task, one per coalescing window, that starts a Cloud Run drain job, so the scheduled drain can drop to an hourly safety net. The `lf` image carries it as `wake_cloud_tasks` (off by default); its fake Cloud Tasks ships in the package for hosts' tests. See `modules/wake-cloud-tasks/README.md`.
- A model vendor that reports its budget spent on a success now closes the key before its 429: `@lf/anthropic` and `lf`'s Anthropic client throttle the API key until the reset named in `anthropic-ratelimit-*-remaining`/`-reset` (a count above zero changes nothing). Modules can use `vendorBudget` and `budgetAfter` from `@listen-fire/engine/public/limiter` (it also reads OpenAI's `x-ratelimit-*` headers). See `docs/contracts/limiter-slot.md`.
- The adapter protocol's "Build your first adapter" walkthrough drives `lf` and `examples/lf-acme` (`lf check`, `lf catalog`, `lf run --webhook`, `lf serve`) instead of the platform's conformance CLI and dev loop.
- The lowering vocabulary (the built-ins' option keys and summaries, the AI tiers, the stdlib families) is generated from one file, `crates/movement-parser/src/lowering/vocabulary/vocabulary.json`, with `cargo run -p listen-fire-parser --features generate --bin gen-vocabulary`; tests hold the checker's standard library and the built-ins reference to it. What a program reads is unchanged.
- `lf serve` and `lf drain` pick up changed, added and removed movement files from the movements module or folder without a restart, checking the new set first. A set that does not check keeps the running one, with the diagnostics printed once. `LF_MOVEMENTS_REFRESH_MS` sets the interval (default 5000). One-shot commands and the wire are unchanged.
- **Embedders:** the movement artifact exports `language_query` (completion, hover, go-to-definition and code actions from the Rust language service) and `story_analysis` (what the check settled, as data: [story-analysis](docs/contracts/story-analysis.md), `Version: 1`), and `@listen-fire/movement-lang` binds them as `completionsAt`, `hoverAt`, `definitionAt`, `quickFixesIn` and `storyAnalysisInRust`. `movement.wasm` grows from 4,065,943 to 4,291,883 B (gzipped 1,271,683 to 1,342,191 B); `movement_parser.wasm` is unchanged. `listen-fire-engine` now depends on `listen-fire-language`, which is published first.
- **Embedders:** the story analysis's effects now say what the program reads: a walk inside `exists(…)` (a hop `WHERE` included) reads its start and landings, `File.read` reads `files`, and `Date.today(zone)` sets `now`, as the earlier TypeScript rule did. `storyAnalysisVersion` stays 1; only the rows' contents change ([story-analysis](docs/contracts/story-analysis.md)).
- **Platform:** presentation surfaces (the editor's completion and hover, the story view) can read the Rust service and analysis for every current pin, and drop the TypeScript dialect they keep for it.
- Publishing (maintainers): the engine crate now depends on `listen-fire-language`, so the crates publish in the order parser, checker, language, engine, module-wire, listen-fire, module-kit (`RELEASING.md`). `@listen-fire/wake-cloud-tasks` is a new package at this release.

## [0.12.0] - 2026-10-23

The first full release of the 0.12 line, and the first of this repository as the language alone: the hosted platform lives in `lf-platform` (same GitHub organisation), which installs the language from the crates and `@listen-fire/*` packages released here. The sections beneath, `0.12.0-rc.2` to `0.12.0-rc.10`, are the detail of how it was reached and stay as history; nothing in them is withdrawn.

**Which pins this release reads.** The language is versioned by its release, and a saved movement is pinned to the release it was written against. 0.12.0 reads a pin with its own compatibility key, `0.12`, which is every `0.12.x` including the `0.12.0-rc.N` pre-releases. It no longer reads the integer pins 1 to 5 (the two-word names are gone), nor any `0.x` pin below the 0.12 key (a `0.11.0` pin among them), and refuses each by name with the remedy: validate it under this release and upgrade (`lf upgrade`, which sets `lf.yaml`'s `engine:` to the running release once nothing is left to fix). A pin newer than this release is refused with "upgrade the engine". Upgrading an automation from integer versions 1 to 4 to 5 remains the platform's, which keeps its own frozen parser for those pins. See `docs/contracts/language-versions.md`.

- The language is the Rust parser, checker and engine, served to JavaScript as two committed wasm artifacts (`@listen-fire/movement-lang`), and `lf`, the command line that builds, checks, runs, serves and operates a project of movements.
- The language is the one formerly numbered version 5 (Dancing Wren); its rules and rewrites are in the [Dancing Wren migration guide](docs/language/dancing-wren-migration.md). Breaking for embedders of the wasm artifacts: their entries take no version, and report their own release (`language_version`, `language_standing`).
- Slots: a project's secrets, movements, store, limiter and models are slots a module can fill (`core: { secrets: … }`, `core: { movements: … }`), each with its wire in `docs/contracts/` and conformance cases in `@listen-fire/movement-engine` (`public/module-wire`).
- Doors keep every delivery as a receipt and a provider's repeated delivery is kept out (`lf deliveries`, `lf deliveries replay`); `lf connect` offers to sign in at once for an OAuth module; a limit of `calls: N, per: <window>` is a rolling window in every limiter; a model call made inside a run names its run.
- Node is 22.23.4 or a later 22.x patch (`engines.node`: `>=22.23.4 <23`); the dependency audit is clean at high severity and CI runs it.
- The `@listen-fire/*` packages publish under npm `latest` and the docs of this release publish as the default under `/docs/0.12/`.

## [0.12.0-rc.10] - 2026-10-22

- `lf connect` on a module declaring OAuth now asks "Sign in now?"; scripted use passes `--yes`.
- A model call made inside a run names the run: the models slot's `models.call` request (and the models door's `HostModelRequest`) carries an optional `runId`, which `lf` sends for a call a run makes, so a host's usage rows can attribute the call to its run. A call outside a run sends none; a module that ignores the field is unaffected. See `docs/contracts/models-slot.md`.
- A limit of `calls: N, per: <window>` is a rolling window in every limiter (lf's built-in, the engine's in-process one and `@listen-fire/postgres-limiter`): no stretch of that length ever holds more than N calls. They were token buckets, which let a burst of N and then one call every window/N put nearly 2N in one window, so a module that declared fewer calls than its provider allows to make up for that can declare the real number now. A refusal's `retryAt` is when the oldest calls leave the window. `@listen-fire/postgres-limiter` keeps each call's instant in a `calls` table; opening it drops the old token columns, and each window starts empty after the upgrade. See `docs/contracts/limiter-slot.md`.
- The built-ins reference names `pdf.render`'s and `web.render`'s `name` setting (and gains a `web.render` entry).
- `web.render` (`@lf/web`) takes a `name` setting for its file like `pdf.render` (`web.render(html, { name: "Q3 report" })`; `.pdf` is added when missing). Without one the file is still `movement-artifact.pdf`.
- `lf connect <module>` for a module that signs users in with OAuth and expects one user credential now ends by asking "Sign in now? [Y/n]" and, on yes, runs `lf credential add --module <module>` in the same command (it asks the credential's name; `--no-browser`, `--headless`, `--public` and `--redirect-port` apply). `--yes`, or input that has ended, skips the offer and prints the next-step line as before.
- `lf deliveries replay` tells the project's wake module (`core: { wake: … }`) of the events it queued, as a door does, so a worker starts at once rather than at the next scheduled drain.

- `lf`'s own Anthropic client throttles per API key, as the TypeScript module does: a 429 on one key no longer closes requests made with another, and the in-flight limit counts per key (the limiter sees a hash of the key, never the key).

- Movement files are read through a core slot, `core: { movements: … }`. The default, `@lf/folder-movements`, is the movements folder `lf.yaml` names, read exactly as before, so a project that names none behaves as it did (same files, same order, same messages). A module filling the slot answers the files by their path under the movements folder (`orders/sync.mvt`): `movements.list`, `movements.read` and `movements.write` by version, so a deployment can keep them in a per-tenant store with no folder on disk. The module's own settings (a tenant) come from `LF_SECRET__<MODULE>__<SETTING>` or the secrets file, never from the secrets slot; a project naming one whose settings neither holds is refused as it loads. `lf.yaml` and the externals folder stay local. Store module authors are unaffected.
- `lf upgrade` and `lf init` write movement files through the movements slot, by version. A file changed between `lf upgrade`'s read and its write is reported (`changed since lf read it; nothing written`) and holds the pin, instead of being overwritten. A movements module that keeps the files read-only (`read_only` with a reason) makes both refuse by name, exit 2, writing nothing: `<module> holds the project's movements read-only: <reason>. Change them where they live.`
- The movements slot's wire is written down in `docs/contracts/movements-slot.md`, with its conformance cases: `lf --contract-movements-slot --dir <project>` serves the project's movements module through lf's own client, and `movementsSlotCases` and `movementsReadOnlySlotCases` (movement-engine `public/module-wire`) hold any movements module to them. `MOVEMENTS_METHODS` joins the other slots' method lists in `engine-contracts/slots`.
- Deploying (operators): a cloud deployment fills the movements slot with `core: { movements: <module> }` and feeds the module's own settings, the tenant among them, through `LF_SECRET__<MODULE>__<SETTING>` (`deploy/lf/README.md`).
- The Evertrace, Dealroom and Gmail handbook sections taught the retired `pollIntervalSeconds` spelling in a `listen` line and its prose; they now teach `every: 10m`. A handbook test runs every fenced example in every public module's section through the checker and refuses a retired spelling.

## [0.12.0-rc.9] - 2026-10-22

- Every delivery a door takes is kept as a receipt holding the events it produced (not its body, headers or signature), written in the door's one write; `lf runs show` names the delivery a run came from. `lf deliveries` lists them (`--subscription`, `--since`, `--json`), `lf deliveries show <id>` prints one with its events and runs, and `lf deliveries replay <id>` queues its events again as a delivery of its own, for `lf serve` or `lf drain` to run against the project as it is now. The drain forgets a delivery after `lf.yaml`'s `deliveries: { retainDays: 14 }` days once its runs are settled and its events are no longer queued. `--ephemeral` keeps its receipts only for the session. A project with no `deliveries:` and no delivery id behaves as before; the state file gains a `delivery` table and `run.delivery_id`.
- A provider's repeated delivery is kept out at the door: an external's `lf-external.yaml` `webhook: { deliveryIdHeader: x-github-delivery }` (or a manifest's `inbound.deliveryId: { header }`, a module's `checkInbound` answer `deliveryId`, an `emit` body's `deliveryId`) names the provider's id, and a second delivery under it at the same subscription is answered `duplicate: true` and runs nothing. Without an id nothing changes. An inline delivery that fails now keeps its pull cursor with its receipt, so its events are recovered by replay rather than by the sender's retry.
- Store modules (a change to the store slot, protocol release rc.9): `inbound.keepDelivery` takes a `delivery` receipt and answers `{ kept }` (false: a duplicate, nothing written), and there are four new methods, `inbound.deliveries`, `inbound.delivery`, `inbound.sweepDeliveries` and `inbound.forgetDeliveryId`; `runs.start` and `events.startRun` take `deliveryId?` and `RunRow` answers it. Every store module must take the wider `keepDelivery` in rc.9; `lf` treats a `null` answer as malformed. A Postgres store gains `lf.delivery` and `lf.trigger_run.delivery_id` (migration 7). See `docs/contracts/store-slot.md`.
- Secrets are a core slot (`core: { secrets: … }`). The default, `@lf/file-secrets`, is the secrets file, SOPS and `LF_SECRET__…` exactly as before, so a project that names none behaves as it did. A secrets module holds credentials elsewhere (a vault a fleet of `lf` workers shares): a token one worker refreshes is kept for all, and two workers refresh it once. A secrets module's own settings come from `LF_SECRET__…` or the secrets file only; a project naming one whose settings neither holds is refused as it loads.
- A secrets module can answer `lf connect`, `lf credential add|update|delete` and a webhook's registration with `read_only` and a reason. `lf` refuses by name (`<module> holds its credentials read-only: <reason>. Add it where it lives.`, exit 2, nothing written); a token refresh is still written back. `lf credential update` now changes the entry in one write instead of a write-back followed by a second write.
- `lf.yaml`'s `oauth: { redirectUri: <url> }` is the redirect URI `lf credential add --public` sends the provider (at authorize and at the token exchange) instead of `<publicUrl>/oauth/callback`, for a relay that holds the registered callback and forwards `code` and `state` to `lf serve`'s `GET /oauth/callback`. `lf connect` prints it among the URIs to register. Unset, nothing changes.
- `lf credential add` and `update` ask a secrets module whether entries can be changed (`secrets.assertWritable`, answering `null` or `read_only` with a reason) before the provider's sign-in, so a read-only module refuses by name before the person is sent anywhere. A module that answered `null` to it (the old test modules) is unaffected.
- The secrets slot's wire is written down in `docs/contracts/secrets-slot.md`, with its conformance cases: `lf --contract-secrets-slot --dir <project>` serves the project's secrets module through lf's own client, and `secretsSlotCases`, `secretsReadOnlySlotCases` and `SecretsSlotBackend` (movement-engine `public/module-wire`) hold any secrets module to them and to the family's eleven cases. `SECRETS_METHODS` joins the other slots' method lists in `engine-contracts/slots`.
- Deploying (operators): a cloud deployment fills the secrets slot with `core: { secrets: <module> }` and feeds the module's own settings through `LF_SECRET__<MODULE>__<SETTING>`, as for the other slot modules (`deploy/lf/README.md`).
- `@lf/anthropic`: a 429 reaches the throttle at once. The keyed provider's SDK client no longer retries a 429 itself (it slept on Retry-After, twice, inside the held permit); the client's own backoff still retries 5xx and network failures. The throttle and the concurrency ceiling of 8 are now per API key (the caller carries a hash of the key, never the key), so a 429 on one key no longer closes calls made under another.
- The engine's zone database moved to tz 2026e (jiff-tzdb 0.1.9), the data Node 22.23 carries. A run across the zones whose rules changed (Africa/Casablanca, Africa/El_Aaiun, America/Inuvik, America/Tijuana, Europe/Chisinau, EST5EDT) may convert differently. The wasm artifacts are rebuilt.
- Node is pinned to 22.23.4 (the eMudhra CA fix) and `engines.node` is a range, `>=22.23.4 <23`, so a later patch keeps the optional modules installed. The dependency audit is clean at high severity, and CI runs `pnpm audit --prod --audit-level high` as its own job.
- The light build (`lf` without `serve`, `--no-default-features --features cli`) builds again, and CI builds it.
- Debug and test builds carry line tables only (`[profile.dev]` and `[profile.test]` in the workspace `Cargo.toml`), so a build directory holds smaller test binaries. The release profile, and so the wasm, is unchanged.

## [0.12.0-rc.8] - 2026-10-22

- `lf connect` of a module package that serves plugins (`@lf/pdf`) installs it as a plugin external (`kind: plugin`), so `lf check` passes without a hand edit.
- `lf resume` with no run steps only what is due: a timer that has come, an await that can resolve now. It no longer runs out every sleep at once, which fired the timeout arm of a run waiting on an approval; `lf resume <run-id>` still runs one run out now, and a resume with nothing due says how many runs wait.
- Under `lf serve`, opening a callback's `url` in a browser (a GET) renders the hosted door's confirm page, a field per parameter, instead of a 404; its form post calls the callback and is answered with a page. A GET never calls it.
- `--dry-run` rehearses the whole run. A rehearsal that parked (on a callback, say) resumed as a real run and made its later writes for real; it now captures them, and `lf call` and `lf resume` print them as not written. `refresh` of a record the rehearsal created moves nothing, instead of failing with "no longer exists" on a module that reads records by id (an engine change: the wasm artifacts need rebuilding).
- `lf call` (and the callback door's log under `lf serve`) reports a call as one line for its run, its writes the body's and the continuation's together, instead of a `called` line and a `run` line with different counts.
- `pdf.render` (`@lf/pdf`) takes a `name` setting for its file (`pdf.render(text, { name: "Q3 report" })`; `.pdf` is added when missing). Without one the file is still `movement-artifact.pdf`.
- `lf run <movement> --text "…"` gives the manual Invocation its `Text`, as "Run now" with pasted text does on the platform.
- A manual run started with no text (`lf run <movement>` without `--text`) reads `run.Text` as `""`, as `Content` already did, instead of absent while typed as text; `run.Text == ""` is the test for no text.
- **Breaking (lf):** email under `lf` matches the handbook. `inbox = connect email` needs no credential: a module whose declared credentials are all optional constructs without `using` (the credential-free schema; sending refuses by name until `connect email using <keys>`). An email listen takes `key` (`listen to inbox { key: "deals" }`), and `lf` routes each message to the listen whose `key` is the plus-suffix of the address it was sent to (`<box>+deals@…`, compared without case); a listen with no key hears mail sent to the box itself, and a suffix no listen has runs nothing (a logged line), where before every email listen ran on every message. A catalog rule change: the wasm artifacts are rebuilt.
- A vendor's rate limit (a 429 with its `Retry-After`) now closes the caller's key in the limiter slot until that wait is over, so every request made as that caller waits it out, in every host sharing the limiter, instead of the one request sleeping while it holds its place. `@lf/anthropic` (TypeScript and `lf`'s own client) throttles for the `Retry-After`, else `rateLimitWaitMs`; `@lf/affinity` declares four requests in flight per credential and throttles a 429 for its `Retry-After`, else 30s; `@lf/web`'s Bright Data zones are limited (SERP 14 a minute, Web Unlocker ten in flight) and a 429 throttles the zone. `vendorWaitMs` and `throttleAfter` are public in `@listen-fire/engine/public/limiter`, and the limiter contract cases in `public/testing`.
- `@lf/postgres-limiter` publishes its `typesVersions` like its sibling packages, so a consumer resolves its types from the published package.

## [0.12.0-rc.7] - 2026-10-22

The language is versioned by its release. The integer language versions and their two-word names
are gone: a saved movement's pin is the version of the release it was written against (`0.12.0`),
and a release reads every pin with its compatibility key (the minor under 0.x, the major from 1.0),
refusing a newer pin or an older key by name with the remedy. Breaking for embedders of the wasm
artifacts: their entries take no version any more (below). The docs of a 0.12 release live under
`/docs/0.12/` (a pre-release's under `/docs/next/`), and the `/docs/v5/` links already released
redirect there. `lf.yaml`'s `engine:` is the project's pin, and `lf upgrade` sets it to the
running release once nothing is left to fix.

- Breaking for embedders of the wasm artifacts (0.12 pre-release line): no entry takes a language version any more. An artifact reads its own release's language, and the host applies the compatibility rule before calling. The parse and spelling entries lose their `version` argument; `check_program` and `check_answer` take an options JSON (`{"upgradingFrom": "0.11.0" | null}`) in place of the two integers; the engine's segment input carries `languageVersion` as a version string; and two new entries, `language_version` and `language_standing`, name the artifact's release and how a pin stands against it. Movement source is unchanged. movement.wasm 4,077,914 → 4,066,321 bytes; movement_parser.wasm 1,308,180 → 1,300,654.

## [0.12.0-rc.6] - 2026-10-22

- The hosted platform (the api, the web app, the dev loop and the deploy images) now lives in its own repository, `lf-platform`; this repository is the language.
- The published `@listen-fire/movement-lang` carries wasm artifacts built from this version (rc.5's were built before its version bump; functionally identical, only the build metadata differs).
- `@listen-fire/fake-channels` exports its `bin` subpath, so `./bin/fake-channels.cjs` resolves (rc.5's `exports` map hid it).

## [0.12.0-rc.5] - 2026-10-21

This pre-release is the last one built from the combined repository. The language now serves
version 5 only, and a pin below 5 is refused by name (upgrading automations from versions 1-4 is the
platform's). The next release splits into `listen-fire` (the language) and `lf-platform` (the hosted
product), which installs the language from these packages.

- The fake third-party services (Slack, Attio, Affinity, email, WhatsApp, the OAuth provider and the rest) are the package `@listen-fire/fake-channels`, with a `fake-channels` command (port from `FAKE_CHANNELS_PORT`). The dev loop, the demo `fake-channels` image, lf's test harness and the examples all start it from there; nothing changes for the demo's image name or port.
- Set `GEMINI_API_KEY` to call Gemini through the Gemini Developer API instead of the project's Vertex endpoint (which was returning 429s for some projects). The service account then serves only OCR and Claude on Vertex; without the key nothing changes.
- A rate-limited model call now waits as long as the vendor's retry-after asks, instead of a fixed 30 seconds.
- The movement artifact (`movement.wasm`) exports two more Rust checker answers, `check_answer` (the engine's `check.program` request as data: diagnostics, stamps, import link) and `check_compatible` (an `IS <Decl>` test of a system's record), so the JavaScript host answers both without the TypeScript checker. The artifact grows by about 4.5 KB gzipped; the parser artifact is unchanged.
- The language serves version 5 (Dancing Wren) only: the Rust parser, checker and engine, and the committed wasm artifacts, refuse a pin below 5 by name ("this automation is written in language version "Luminous Owl" (4), which this release does not support …"). Upgrading an automation from versions 1–4 to 5 is the platform's (`upgradeAutomation`), and the platform keeps reading and running those pins with its own frozen parser and the TypeScript engine; `lf upgrade` rewrites version 5 files only. Both artifacts shrink (movement.wasm 1,288,555 → 1,272,392 bytes gzipped; movement_parser.wasm 366,623 → 363,328).
- Identity matching treats blank text as no key at every language version. A run pinned to version 1 (Quiet Heron) used to match an empty identity field against another empty one; it now decides as version 5 does, so a blank never matches and never selects a record on its own.

## [0.12.0-rc.4] - 2026-10-20 (pre-release)

A third pre-release of the 0.12 line, published the same way as rc.2 and rc.3.

### hover

- The platform's WhatsApp number door saves each message durably before acknowledging Meta, so a restart, deploy or frozen instance no longer loses it; Meta's resends never dispatch twice. The WhatsApp module's events now carry the message id as their idempotency key, so lf also runs a resent message once.

- lf reads a PDF's text layer in a short-lived child process (30 s, 64 MiB input, a 2 GiB memory limit on Linux), so a malformed or hostile PDF can crash only that child, never `lf serve`. Such a file is reported unreadable; it is not sent to paid OCR.

- **A new core slot, `ocr`**, empty by default. With it filled, lf reads a born-digital PDF's own text and sends scans and images to the slot, so `extract()` reads screenshot decks with no change to the movement. `@listen-fire/document-ai` fills it with Google Document AI; the models module's `models_ocr` entry fills it with Gemini. Plugins reach it through `ctx.ocr` (the dealflow URL plugin now reads screenshot PDFs). Each read counts against the run's cost cap. Both modules, and `@listen-fire/models`, ship in the lf release bundle and the lf image.

- **`@listen-fire/models` fills lf's models slot with Gemini, OpenAI, Anthropic or Vertex**, mapping movement model names as the platform does (`model_map` setting). Models modules may publish their prices (`models.prices`). lf refuses a call the run cannot afford before making it, and under a cost cap that refusal pauses the run (`lf resume` carries on) instead of failing it. lf refuses an answer that used tokens but reports no cost. `judge-llm` runs as lf's judge on any vendor, through lf's models door.

- The Slack app's events and button doors now save each delivery before acknowledging it. The work runs from the queue, so a restart or a frozen instance no longer loses it, and a Slack retry never dispatches twice.

- Hover in `.mvt` files leads with what the adapter or plugin says about itself, then the record's fields and where a walk can go next. Comments get no tooltips, and plugin package names get one. Adapters, record types, fields, edges and plugins may send an optional `description`, which the catalog snapshot carries (still contract version 1). The built-ins reference now lives with the language (`crates/movement-language/src/builtins.md`); the handbook reads it from there.
- A Zed extension for movement files (`editors/zed`), launching `lf lsp`.

## [0.12.0-rc.3] - 2026-10-20 (pre-release)

A second pre-release of the 0.12 line, published the same way as rc.2: images at this tag only, npm under `next`, a pre-release GitHub release, docs under `/docs/next/`.

### rc3-build

- **lf in the cloud.** `lf serve --doors-only` (`LF_DOORS_ONLY=1`) is for compute billed by the request. It runs no drain. `/hooks` and callback links queue their work and answer 202, listing what they queued; a drain (`lf drain`) runs it. An unrecognised `LF_DOORS_ONLY` value is refused.
- **A new `wake` core slot**, empty by default. After queuing work, and only once the write has committed, lf tells it "ready now" or "ready at T", so whatever starts lf's workers (such as a cloud task queue) can start one then. A failed wake is logged and the work stays queued. Its wire and conformance cases are in `docs/contracts/wake-slot.md` and `lf --contract-wake-slot`. A core module reached only at its `url` now passes the manifest check.
- **`@listen-fire/s3-files` (`@lf/s3-files`)** fills the files slot with an S3-interface bucket (AWS S3, Google Cloud Storage, Cloudflare R2, MinIO). Its credentials live in lf's secrets.
- **`@listen-fire/postgres-limiter`** fills the limiter slot from Postgres, so many lf workers share one count. Permits expire on the server, and its tables live in their own schema.
- **The lf cloud image carries both slot modules** (`s3-files`, `postgres-limiter`) with ready install entries, so a deployment needs nothing from npm. Neither is a default. The image build also works again: it now copies the Rust module example and reads its own ignore file, since the repository one leaves out `crates`.
- **Rate limits can count a module's own provider requests, retries included.** A module that declares `hostLimits: true` (never inferred from `limits`) asks lf's limits door before each request: through `ctx.fetch` in the TypeScript kit, or `ctx.permit()` in the Rust kit. lf then stops counting the call itself. This is an additive change within adapter protocol 2. Declare `hostLimits` only if every provider request goes through the kit; otherwise lf counts each call once, as before.
- **lf: a crash no longer leaves run state half written.**
  - A park, an event's receipt with its run, and an inbound delivery's cursor with its queued work are each written in one transaction. The store contract gains `parks.commit`, `events.startRun` and `inbound.keepDelivery`.
  - A run whose worker died is failed with "worker lost: lease lapsed". Drains check for these every 30 seconds.
  - A failing queue row backs off from 30 seconds to an hour, then gives up after 10 attempts and fails its runs (Postgres migration 5).
- **The legacy pipelines are gone.**
  - Dropped: pipeline configurations, inputs, outputs and message types, the dealflow pipeline, and the output-run tables, with the columns that pointed at them.
  - Also removed: the pipeline-runs usage limit and the per-pipeline LLM usage view.
  - Saving a movement no longer needs a pipeline configuration. A deploy applies the drop.
- **lf: a movement's return value is its run's output**, as a cron job's is. Every run records it in its history, capped at 64 KiB of JSON; a returned file is kept as a reference. `lf run`, `lf resume` and `lf call` print it, and `lf runs show` and the `--json` documents carry `returned`. Runs that events start send it nowhere, and no door ever answers with it. `@lf/postgres-store` adds migration 6: run `lf connect @lf/postgres-store` to migrate.
- **Breaking (lf): lf refuses to read a `secrets.yaml` that group or other users can read**, the way ssh refuses an open private key. This applies to the project file, `~/.config/lf/secrets.yaml` and `LF_SECRETS_FILE`; Unix only. The error names the file; fix it with `chmod 600 <path>`. Files lf writes are always 0600, and the `LF_SECRET__*` env vars are unaffected.
- **Breaking (lf): `{lf}` in a module's `lf-external.yaml` env now means the module's own folder**, `.lf/externals/<name>/`, not the project's `.lf`. A manifest that wrote `{lf}/externals/<name>/x` should now write `{lf}/x`.
- **The deploy check no longer moves a saved automation onto a newer language version.** It reports the automations that validate clean under the newer version as ready to upgrade. Only an explicit upgrade moves the pin: `lf upgrade`, or `upgradeAutomation` over MCP.
- **Extraction graphs, extraction plugins and the `/enrichment` page are removed**, along with the admin trigger-events page. Movements are now the only automation into the knowledge graph. A deploy drops their tables.
- **Removed: the in-platform agent** (the assistant panel, the model onboarding chat, `/v1/system/conversations`, `pnpm dev:chat`). Use your own agent over the MCP connectors; every MCP tool is unchanged. Conversation history tables are kept, read-only.
- A GET to a webhook door answers 404, as before, unless its provider checks its own inbound (Meta's handshake).
- The lf crate ships its own copy of the model price table, so `cargo publish` works. The published crate set now includes `listen-fire-module-wire` and `listen-fire-module-kit`. The Chromium image ships Noto fonts.

### merge-3

- `ctx.kv.compareAndSet` is atomic everywhere: on the platform an ask or a grant is written by one conditional statement, and the file kv (`MODULE_STATE_DIR`) writes under a lock file, so processes sharing the directory never lose a write.
- A models module's `models.call` answer carries `usage` (the tokens it spent), required; lf reports it as the call's usage and refuses an answer without it, and the module's `cost` counts against `maxRunCostUsd`. lf's own models module served over the wire honours `maxTokens`.
- The store contract gains `processes.list` and `processes.swap`: the module processes lf started, written by compare-and-set on the list's version, so two lfs on one store never overwrite each other's entries (SQLite, Postgres migration 4, the HTTP store wire, the Rust kit's Store trait). Postgres migration 3 stays retired.
- The platform's webhook door knows whether a remote install checks its own inbound from the install's stored manifest, so an unsigned delivery to a host-verified install is refused without resolving the module.

### kit-contracts

- `@listen-fire/module-kit` no longer depends on `@listen-fire/engine`. What a module is written against now lives below the engine: the runtime-neutral contract in `@listen-fire/engine-contracts` (the adapter contract and its manifest, the catalog's schema types and positions, the Expression vocabulary, plugins as data, model names, the team header), and what a Node host shares with its modules in the new `@listen-fire/module-runtime` (a live adapter's file bytes as a stream, the secrets family with OAuth 2 refresh and connect, the in-memory vault, the browser slot, the queue). The engine's public entries re-export both, so existing imports keep working; module tags and type ids are unchanged.

### i-procs

- lf starts a module's process only when a run or check needs one (only the externals the movements import), keeps it up while used, and stops it after `moduleIdleTimeout` seconds unused (lf.yaml, default 300). A crashed module starts again on its next call; one call may take `callTimeout` seconds (default 600). First-party `@lf/*` modules and any marked `trusted: true` in their `lf-external.yaml` share one Node process (`serve-module` now serves several modules, each under its own path, with `MODULE_MOUNTS`); every other module gets its own. Module processes exit with lf, and ones a killed lf left behind are stopped on the next start (tracked in the store). `runtime: node 22` in `lf-external.yaml` is checked before a module starts (a served module defaults to node 22). A local module runs with your permissions: there is no sandbox yet.
- `lf lsp` reads the catalog again when a file is saved, and when a module process lf started ends on its own (a crash, or a module reloading itself): the read starts it again, so the editor sees the restarted module without restarting the language server.

### i-rustkit

- **Modules in Rust: `listen-fire-module-kit`** (`crates/module-kit`). A trait per module kind (`Adapter`, `Plugins`, and the core slots `Store`, `Limiter`, `LoopGuard`) and a `Host` that serves one or several of them over adapter protocol 2 HTTP, each at `/<name>`, on loopback TCP (`PORT`, prints `listening <port>`) or a Unix socket (`--socket`/`LF_MODULE_SOCKET`). A host is its own process; lf reaches it as any module server (`url:` in `lf-external.yaml`). Example: `examples/rust-module`.
- The protocol's envelope, JSON in JavaScript key order and every result's schema check move from lf into `listen-fire-module-wire` (`crates/module-wire`), which lf and the kit share. No behaviour change in lf.
- A Rust module host that lf starts by `command:` exits with lf, as serve-module does (`LF_EXIT_WITH_PARENT`: its stdin closing, or being re-parented to init).

### i-wire
- One transport for every module kind: every core slot (store, models, judge, files, limiter, loopGuard, browser) speaks adapter protocol 2's HTTP — a Unix socket on the same box, loopback TCP without one, HTTPS for a remote module (`url:` in lf-external.yaml) with per-install outgoing auth (a Google identity token from the metadata server, or a static bearer). The store, limiter and loop guard stdin/stdout JSON-RPC wire is retired; `lf --contract-<slot>` servers speak the wire on `--listen`. New slot methods for models (no streaming), judge, files and browser (docs/contracts/*-slot.md, shapes in `engine-contracts/slots`), with conformance suites (`movement-engine/public/module-wire`) run against lf's built-ins.
- `ctx.kv.compareAndSet(key, expected, value)`: write only if unchanged (memory, file and the platform's kvs). serve-module listens on `MODULE_SOCKET` and prints `listening unix:<path>`.
- A core slot's module that lf starts (store, models, judge, files, limiter, loopGuard) is started as every other module process is: on its first call, stopped when idle, started again after a crash, on a Unix socket that stays the same across restarts. A browser module is started with the session and held, since the modules lf hands it to call it directly. serve-module's shared host listens on `MODULE_SOCKET` too, each module at `http+unix://<socket>/<path>/`.
- The Node module-wire client, server and starter live in `@listen-fire/module-runtime/module-wire` (movement-engine's `public/module-wire` re-exports them), so the module kit reaches the browser over the wire without depending on the engine. `lf --contract-<slot>` exits with its parent under `LF_EXIT_WITH_PARENT`, which the Node starter now sets.

### i-inbound

- A module can check its own inbound requests (protocol 2, additive: `inbound.scheme: module` with the `checkInbound` method). The host hands it the raw request and sends its answer: the events, a refusal, or a reply such as a handshake. The platform's webhook door and `lf serve` use it when a module declares it, and the door takes GET for such a module; declared signature schemes are unchanged.
- `lf` can now receive email and WhatsApp. `@lf/email` takes Mailgun and Resend deliveries at `/api/public/webhook-sync/email/<install>`, and `@lf/whatsapp` answers Meta's verification handshake, checks Meta's signature and reads inbound media by Meta's id.

### i-plugins

- **Plugins are keyed by module and name.** Two modules can each serve a plugin of the same name: `@lf/pdf` and `@lf/web` both have a `render`. Movement syntax is unchanged: ``import { `@lf/web` as web } from plugins``, then `web.render(…)`. A bare import of a name that two packages serve (`import { render } from plugins`) is refused, naming both packages and the package import to write instead; a bare name only one package serves works as before, so saved movements on versions 1 to 4 run unchanged. A catalog snapshot's plugin keys are now `@lf/web/fetch_url` for a package's plugin, each spec carrying its `name`; a snapshot with plain names still reads.
- **`@lf/web` has a `render` plugin: text or HTML drawn as a PDF by the host's browser.** `web.render(text, { pageSize, margin })` has the call shape of `pdf.render`. HTML (a document, or markup such as an email body) keeps its layout; plain text is put on a page with its line breaks kept. It prints through the host's browser slot (the page's print to PDF), so any text the browser's fonts cover prints, with no `?` substitution and nothing added to the core image. With the slot empty (`lf`, the slim API image) the call is refused by name, as a gated document is; there is no fallback to `pdf.render`'s writer. Scripts in the HTML do not run.

### au-delete

- The legacy v3 output pipeline is removed (its executor, per-destination adapters, authoring agent and the `knowledge.outputAgent` / `knowledge.expressionWriter` tRPC routes). It had no remaining callers; movements are the only way data moves. A migration sets any stored v3 output (`pipeline_output.config_version = 3`) still marked live or dry-run to `off`; its config is kept.
- The frozen translation-graph evaluator and its parity-era schema tests are removed from the platform and the engine package. Movement results are unchanged.

### au-units

- **`system` is a module, `@lf/system`** (`modules/system`), hosted in process by the platform. Platform-supplied: it reads the platform's own records of runs and events, so it is never published or shipped with lf. Movements, events, fields and timing are unchanged (recorded parity: the whole read surface and the poll replay identically). Switching back is one line (`BUILTIN_MODULES`).
- A module's poll now receives the automation its listen belongs to (`movementId`, optional, protocol 2 minor), so a source about automations can keep an automation from being told about itself.
- **Listen-Fire Valuations is a module, `@lf/native-valuations`** (`modules/native-valuations`), hosted in process by the platform. Platform-supplied: it calls the platform's own Valuations API, so it is never published or shipped with lf. The movement tag (`native-valuations`), credential type, events, fields, writes, commands and the hosted webhook URL are unchanged (recorded parity against a fake Valuations API: the whole surface, the computed `Valuations` edge, writes, commands, inbound and the webhook lifecycle replay identically). A credential that names no base URL still means the platform's own address (`API_BASE_URL`). The credential is now read on every call, so a rotated api-key is seen at once. Switching back is one line (`BUILTIN_MODULES`). The Valuations product itself (its REST routes, schema and the outbox worker that sends the webhooks) stays in the platform.
- Valuations deliveries are now verified by the module's declared inbound (the same `attio`-style HMAC over the same headers). Existing subscriptions keep today's leniency; a subscription created from now on with no usable secret refuses deliveries (every registration mints one).
- `defineModule` accepts a manifest naming the package's bare name as spelled (`native-valuations` for `@lf/native-valuations`) as well as its slug.
- **WhatsApp is a module, `@lf/whatsapp`** (`modules/whatsapp`), hosted in process by the platform. The adapter, the Meta inbound parse and the Meta Cloud API client its sends use moved; the platform hands it its one Meta app (the same `WHATSAPP_*` and `TWILIO_ACCOUNT_SID` env) as the module's credential, and its files. Unchanged: webhook URLs, their verification and verify-token handshake, phone verification (OTP), which phone belongs to which team, the adapter type, trigger kinds, events, fields and every send (recorded parity: the whole surface replays identically on the old line and on the module). Published: lf can serve it with your own Meta access token and phone number id. Switching back is one line (`BUILTIN_MODULES`).
- **`email` is a module, `@lf/email`** (`modules/email`), hosted in process by the platform and published. It holds the adapter, both providers' inbound parse and signature checks (Mailgun's HMAC, Resend's Svix), the Resend message and attachment fetch, and the outbound senders (Resend, Mailgun, the dev loop's outbox). The platform's own mail (magic links, signup confirmation, notices) sends through the module's sender, built from the same environment as before. Unchanged: inbound addresses, the adapter type and its `mailgun`/`resend` aliases, trigger kinds, routing keys, every accept/refuse answer at the doors, and every env var. Routing mail to a team, the dropped-mail and outbound-email ledgers and the doors' routes stay with the platform. Recorded parity: the adapter, the doors and the senders replay identically on the legacy line, the module in process and (adapter) the module served as a process. Switching back is one line (`BUILTIN_MODULES`).
- Hosts other than the platform can run `@lf/email` with a user's own Resend or Mailgun account as its `email` credential (`resendApiKey`, `mailgunApiKey`, `mailgunSendingDomain`, `from`, …); `emailSenderFrom` makes a sender of that credential. The engine no longer exports the mail doors (`movement-engine/public/inbound`); import them from `@listen-fire/email`.

### au-light

- **A light `lf`.** `cargo install listen-fire` is unchanged (the default features are the full `lf`). `cargo install listen-fire --no-default-features --features cli` builds a light one for embedding or a small box: SQLite store, local and `serve-module` modules, `lf check`, `lf run`. It leaves out the Anthropic client (`anthropic`), the OAuth2 sign-in and token refresh (`oauth`), the Postgres store and its TLS (`postgres`), the inbound doors and `lf serve` (`serve`), and with them the whole TLS stack. Each omitted piece refuses by name when a project asks for it ("this lf was built without the `postgres` feature…").
- **`@listen-fire/model-providers` is chat only.** Embeddings, image generation and transcription are now `@listen-fire/embedding-providers`, `@listen-fire/image-providers` and `@listen-fire/transcription-providers` (import `embed` from `@listen-fire/embedding-providers`, and so on). The vendor SDKs stay optional peers.
- **S3 storage and Google OCR are optional packages**: `@listen-fire/files-s3` and `@listen-fire/ocr-google`, `optionalDependencies` of the api, so `pnpm install --no-optional` leaves out the AWS and Google Cloud SDKs. A default install and the same environment behave as before; a build without a package whose variables are set refuses at first use, naming it.
- An embedding host with no file-text module now fails an `extract` over a file naming the file ("this host has no file-text module, so it cannot read the file "deck.pdf"").
- The api no longer depends on `@langchain/*` or `@slack/events-api` (nothing imported them), and the unused `lib/ocr` copy of the OCR code is gone.

### s-logs

- Set `LOG_FORMAT=json` to log one JSON object per line with a Cloud Logging `severity` (`DEBUG`/`INFO`/`WARNING`/`ERROR`/`CRITICAL`), `message`, `timestamp` and `contextId`. The default is unchanged. Boot refuses any other value.
- New optional database pool settings for small Cloud SQL instances: `PRISMA_POOL_MAX`, `KYSELY_POOL_MAX` and `KYSELY_POOL_IDLE_TIMEOUT_MS`. Unset keeps today's pool sizes. Boot refuses a value that is not a whole number in range. See `deploy/SELF_HOSTING.md`.

### s-redis

- Redis is now truly optional. With `MESSAGE_QUEUE_REDIS_HOSTNAME` unset (or, on compose, set empty in `deploy/.env`, which also keeps the bundled Redis from starting), the favicon cache, MCP OAuth in-flight state and the runaway-loop guard's counters live in one small expiring Postgres table (`automations.cache_entry`, added by a migration) instead of nothing or process memory. They are now exact across API instances and survive a stop between requests; the loop guard pays one database round trip per dispatch. With the hostname set, Redis is used exactly as before. Defaults are unchanged: compose still runs the bundled Redis unless you ask otherwise.

### s-enqueue

- **No movement runs inside a request.** Run now (the app, `POST /automations/run`, the trigger Send box), event replay (the app and admin), inbound email, WhatsApp, and a fired callback button or link now store the event, queue a work row and answer; whichever worker drains next runs the movement, as Slack and the webhook doors already did. A deployment whose api stops between requests no longer loses or stalls those runs; one with an always-on worker sees the same runs, a moment later.
- **Run now and replay answer with the run's id at once** and the caller follows it: the app polls the new `movement.runStatus` (admin: `crossTeamOps.replayRunStatus`) until the run settles. A run waits in the queue as `running`; a paused listener or a guard settles it `failed`, naming why.
- **Retrying a request no longer starts a second run.** Run now takes an optional `requestId` (the app sends one per press); a retry with the same id gets the first run back. WhatsApp messages are now deduplicated on their message id, as email already was on its Message-Id.
- **A loop-guard throttle's held event is released from the work queue**, not an in-process timer, so a restart no longer drops the release.
- **A fired callback answers 202** (recorded, the body queued) on the HTTP callback door, where it used to answer 200 after starting the body in the request's process.

### s-image

- The API image is now built in two variants and carries production dependencies only. `ghcr.io/listen-fire/api` is unchanged in features (it keeps Chromium); new `ghcr.io/listen-fire/api-slim` leaves Chromium out for a smaller image and faster cold start. Document fetches behind browser-rendered viewers (DocSend, Papermark, Notion) and PDF rendering fail on the slim image with an error naming the browser variant. Compose runs the browser variant unless `LISTEN_FIRE_API_IMAGE` and `LISTEN_FIRE_API_TARGET` are set (see `deploy/SELF_HOSTING.md`, "Image variants"). The demo's seed and fake CRM services now run the compiled scripts, not ts-node.

### n-browser

- **The browser is a slot the host fills.** A module asks for a page through `ctx.browser`; the platform's api image fills it with Chromium (`@lf/chromium`), and lf, `serve-module` and the api-slim image leave it empty, so a module asking for a page is refused naming the slot. Limits are the slot's: 2 sessions at once, 5 minutes each. Wire and contract suite: [browser-slot.md](docs/contracts/browser-slot.md).
- **The gated-document reader moved into `@lf/web`.** DocSend, Pitch, Canva, Google Slides and Docs, Papermark, BriefLink, Tome, Figma and Notion are read by the module through the browser slot, not by the platform. On the platform nothing changes: same pages, same PDFs, same alerts. Off the platform a gated address fails naming the empty browser slot (it said "the platform's gated-document browser" before); a host that lends a browser gets the document read and kept in its files. A shared Google Drive file is read with the credential's new optional `googleDriveApiKey` off the platform (the platform keeps `GOOGLE_DRIVE_API_KEY`).
- **lf:** `core: { browser: … }` is refused: lf has no browser module.

### au-ask

- **`ask` is a module: `@lf/ask` (`modules/ask`).** Nothing changes for a movement: `asks = ask()`, the eight families, `Url`, `State`, `Cancelled`, and reading, writing or awaiting `Response` behave exactly as before, under the same `ask` type. The module owns what an ask is (the families, the answer each accepts, open → answered or expired, the first answer standing); the host keeps the records in its kv, answers at its own door, and wakes a run parked on an ask when the ask settles.
- **On the platform nothing moves.** The asks table is the module's kv, so asks raised before this release (open, parked on, or settled) answer, cancel and wake exactly as before. The answer link stays `/api/asks/<token>`; the link page, Slack and Telegram buttons, MCP, the control tower and `POST /v1/asks` all answer through the module. Whoever waits on an ask is now told from one place, the table's settle; an ask closed because its run went away also queues a wake, which finds nothing parked and does nothing.
- **A host with no answer door refuses to raise an ask, by name**, rather than minting a link nobody can open. lf does not host `@lf/ask` yet.

### au-engine

- **The engine package no longer carries a model vendor, Google auth or a logging library.** `@listen-fire/engine`'s runtime dependencies are now engine-contracts, movement-lang, shared, zod and safe-stable-stringify. Nothing an operator sets changes, and saved movements run as before.
- **New `@listen-fire/anthropic` (`@lf/anthropic`, the models slot's module for Claude).** The Anthropic client, its web tools and structured output, the chat seam, the keyed provider, the extraction and `AI()` clients, the JSON reply reader (`parseJson`, `parseJsonReply`) and the price table (`prices.json`) moved here from the engine. Embedders: import them from `@listen-fire/anthropic`; the engine's `public/anthropic` and `public/json` entries are gone, and `public/models` no longer carries the clients or prices. The Rust `lf` embeds the same `prices.json` (its own copy is gone), and both clients are tested against the module's shared fixtures.
- **New `@listen-fire/judge-llm` (`@lf/judge-llm`, the judge slot's module).** The LLM identity judge (its rules, prompts and recorded replay) moved here; the engine keeps the slot. The platform fills it as before.
- **Google service-account auth left the engine.** Vertex and Gemini get it from `@listen-fire/model-providers` (`google-auth-library` is now its optional peer); the platform's Gmail adapter owns domain-wide delegation and the mailbox allowlist; Gmail scopes come from `@listen-fire/gmail`. The engine's `public/google-cloud` entry is gone.
- **Engine logging is a hook.** The engine logs through one replaceable hook (`routeEngineLogsTo` in `public/log`) that prints the same text or `LOG_FORMAT=json` lines to stdout by default. The api server keeps winston for request lines and uncaught exceptions, in the same line format.
- **`tsx` is now an optional peer of `@listen-fire/module-kit`.** `serve-module` serving a built module needs none; install `tsx` beside it to serve a module written in TypeScript.

### n-pdf

- **A PDF is the `@lf/pdf` plugin's, not Chromium's.** ``import { `@lf/pdf` as pdf } from plugins``, then `pdf.render(text)` is a file (A4 by default, Helvetica, the text wrapped at the page edge, spaces and line breaks kept). Settings, last: `{ pageSize: "a4" | "letter", margin }` (points). No browser, no dependency, no font to ship, so the core image stays small. A character outside Latin-1 and the Windows-1252 punctuation (CJK, emoji) prints as `?`, and the run is warned, naming `@lf/pdf` and that a Unicode PDF module can replace it. The platform loads the module in process; `lf` serves it with `serve-module` like `@lf/web`.
- **Language versions 1 to 4 keep `FILE(text, "pdf")`**, drawn by the same writer. From version 5 `FILE(…, "pdf")` and `File.from(…, "pdf")` are `MOV_V5_SPELLING`, with `pdf.render(text)` as the rewrite (not marked safe, because the import is yours to add), and `pdf` used without its import offers the import line as a fix. `File.from(…, "text")` is unchanged. Added to the platform's plugin catalog as the second package after `@lf/web`.
- **Plugin answers can carry files and warnings** (adapter protocol 2, additive): `files` (bytes inline as base64, stored by the host and put at `data.<field>`) and `warnings` (each a warning on the run, `MOVENG_PLUGIN_WARNING`). A plugin declaring a `value` output of type `file` answers it as `files.value`.
- In `lf`, a `"pdf"` kind that only meets the host at run time (`File.from(t, kind)`) fails naming the plugin, and `lf`'s own writer is gone.

### n-kg

- **The knowledge graph is a module, `@lf/kg`, that the platform supplies.** Movements import and use it exactly as before (`` `@lf/kg` ``, `connect kg`, the same record types, edges, `Record Change` event and listen settings); versions 1 to 4 keep their behaviour. The module reaches the graph only through a store the platform hands it, so nothing about the graph is built into the engine any more.
- **A graph change now runs its listening movements as queued work, never inside the API process's graph loop.** With `KNOWLEDGE_MUTATION_DELIVERY=local` (the default), the automations drain takes each change off the graph's outbox and queues one receipt and one run per matching listen, as for any adapter's webhook; the server's drain loop or a scheduled `drain:once` runs them. Each change is stored as a trigger event (visible and replayable like a webhook's), and the run-mode, loop-guard and `suppress_self` gates apply as they do to every other source. No setting changes. In a process that mounts `knowledge` without `automations`, `local` events now wait undelivered instead of failing on a backoff (`up.sh` already sets `webhook` there).
- With `KNOWLEDGE_MUTATION_DELIVERY=webhook`, a graph listen's `type:` and `fields:` now narrow which changes fire it (before, that path did not check them, so any change could start any graph listen), and its signed deliveries are held to the platform's rule for signed inbound (subscriptions that existed before keep their old leniency).

## [0.12.0-rc.2] - 2026-10-19 (pre-release)

This is a pre-release for trying out, not the full 0.11.0 line's replacement: container images are
published at this tag only (never `latest`), npm packages under the `next` tag, the GitHub releases
are marked pre-release, and the docs are under `/docs/next/`. The big change is language version 5; the
rest of this section is its detail.

**Language version 5, Dancing Wren, is a PREVIEW.** Existing automations keep their version 1 to 4
pins and run unchanged. Version 5 is opt-in: an automation moves to it only through the explicit
upgrade (`lf upgrade`, or `upgradeAutomation` through the API), never by an ordinary edit or the
release itself. Expect the version 5 rules and their diagnostics to still shift before the full
release.

Language version 5, **Dancing Wren**, arrives. New automations are written in it. Every change in
it is a refusal, so an automation that uses a retired form has an error under 5, stays on its
version, shows Review and behaves exactly as before; rewrite the form and upgrade (`lf upgrade`,
or `upgradeAutomation` through the API). Versions 1 to 4 keep their behaviour (proved by a version
4 conformance corpus). Every rule, with rewrites, is in the [Dancing Wren migration
guide](docs/language/dancing-wren-migration.md).

**An upgrade rewrites the old spellings, when asked.** `upgradeAutomation` (and the agent tool)
first rewrites an automation by the fixes the checker offers under 5 that are marked safe (they
provably keep the meaning), and lists the others with their rewrite (`applyAllFixes` applies them
too); only the rewritten text is judged, and when it is clean the text and the pin move in one
save. An automation left with errors keeps its text and its pin, and what is left is listed
against the rewritten text. The deploy check never rewrites an automation's text: it moves a pin
only when the text as written is already clean under the newer version, and otherwise tells the
team an upgrade can rewrite it. For a local project, `lf upgrade` rewrites the movement files in place
(`lf upgrade --check` prints the diff); `pnpm --filter movement-lang language:upgrade` does the same
for any file or a program on stdin. `AT(x, "k")` is rewritten to `x["k"]`, which keeps a record's
refusal (`x.k` would read the field). A narrowing a host registers matches a hop's WHERE however
the field read is spelled (`e.action` under 5, `action` before). Comments and layout outside the rewritten spans are kept byte
for byte; on text already in the version 5 spelling it changes nothing.

**Every built-in integration is now a module, and the six bundled plugins are one.** Granola,
Evertrace, Dropbox, Google Sheets, Google Drive, Gmail, Affinity, Airtable, Attio, Telegram and
Slack run from `modules/<name>`, and the bundled plugins from `@lf/web`; the platform loads each in
process and `serve-module` serves the same code everywhere else. For a team nothing changes: each
was held to a recording of its old adapter (same requests, answers and writes), webhook URLs,
signatures and stored credentials are untouched, and each can be switched back with one line.
**Action may be needed:** Affinity, Airtable, Attio and Slack webhooks whose subscription has no
signing secret (missing, blank or a placeholder) are now refused; Affinity needs the account's
Webhook Signature Key, then the listen registered again. The API logs at boot how many live
subscriptions this refuses. A separately run module's server secret now belongs to its install
and the provider credential to the connection (`connect … using …`), on the platform, in `lf` and
in `lf-host`; one new nullable column, `external_service_credentials.declared_credential`. A
module served as a process hands out its files' bytes at one-use URLs under `MODULE_PUBLIC_URL`
(else the address it binds), never under the address a caller claims. Off the platform, `@lf/web`
refuses a LinkedIn profile or gated document address by name. The sections below, one per stream
(`ev4-*`), have the detail.
### r-fileown
- **Files uploaded before the upgrade are readable again by the team that used them.** A migration gives each older upload (stored as `<uuid>/<name>`, such as a Run-now upload a parked run still holds) the document row the file check reads, for the one team whose events, runs, parks, callbacks, asks or documents reference it. A file two teams reference gets no owner (the deploy log counts them); a file nothing references stays unreadable. The check itself is unchanged.

### r-rehearsal-fixes

- **The `migrate` log no longer shows the database password** (the runner reads `DATABASE_URL` from the environment; the AWS and Fly guides stop passing it as an argument). **The MinIO warning ends once the copy is done:** a successful `copy-from-minio` records `minio_copy_done` in the config volume. **`up.sh --demo`** now starts the fake CRM the seed needs. **`POST /automations/run`** accepts an automation name.
### r-guardslot

- **The loop guard is a core slot, off by default.** What `r-loopguard` built into the run host is now the `loopGuard` slot, filled by `@lf/fingerprint-guard` when `lf.yaml` says `core: { loopGuard: "@lf/fingerprint-guard" }`. With no guard, neither lf nor the platform suppresses anything and a movement's own write echoing back runs it again (the platform's `suppress_self` flag is unchanged). The guard's memory moved out of the store: its own file `.lf/guard.db`, or a shared Postgres database (`url`, schema `lf_guard`); the store wire's `writes.*` methods and Postgres migration 3 are gone. Wire and contract suite: [loop-guard-slot.md](docs/contracts/loop-guard-slot.md). `examples/lf-attio` opts in.
- **Who issues a webhook's signing secret** is declared: a module's `inbound` may say `secretIssuedBy: provider` (adapter protocol 2, additive; absent means `installer`). `lf connect` then asks for no webhook secret, and `lf serve` (and the platform's listen reconciliation, for a built-in) withdraws a registration that returns none while none is held. `@lf/attio` and `@lf/airtable` declare it.
### r-grandfather

- **Existing webhook subscriptions keep the old leniency.** Every subscription row present when this release's migration runs is marked `grandfathered_unsigned`; while it holds no usable secret, Attio and Airtable verify as before (against an empty key) and Affinity accepts any delivery. Setting the secret makes it strict. New subscriptions are always strict. The boot log counts grandfathered unsigned subscriptions per module.
### r-attio-walk

- **`lf serve` registers a source's webhook itself.** On start, each module that registers webhooks (`ensureEventSubscription`, e.g. `@lf/attio`) gets one for the events its live listens name, at `<publicUrl>/api/public/webhook-sync/<provider>/<credential>`; the id, events, URL and the secret the source issues are kept on that credential, so a restart changes nothing and a removed listen removes the webhook. `lf connect <module> --base-url / --oauth-authorize-url / --oauth-token-url` point a module and its sign-in at a fake or proxy. `@lf/<name>` resolves in the workspace lf was built in. Attio's `record.created` and `record.deleted` carry an idempotency key, so a redelivery runs nothing. Walkthrough: [examples/lf-attio](examples/lf-attio/README.md).
### r-json

- `lf` gains `--json` on `check`, `catalog`, `run`, `resume`, `call`, `cancel`, `runs`, `connect` and `credential list`: one stable JSON document per command, so agents need not parse the human text (docs/lf-json.md). New `lf runs show <run-id>`: one run's status, event, trace, writes, cost and what it is parked on.
### r-doclinks

- Every hover link the language server emits points at a real built docs page and heading, under one base constant (`https://listen-fire.github.io/listen-fire`); a test builds the site and checks each. `lf-json` joins the site; `Text.includes` and `List.includes` get handbook entries.

### r-lsp

**`lf lsp`, a language server for movement files.** Diagnostics (the Rust checker, against the project's catalog, 200 ms after an edit), completion (what is in scope, fields after `.` and through a hop's alias, the edges a walk can take next, built-ins as version 5 spells them, module tags in imports, a listen's settings keys, credential names after `using`), hover with a link to the versioned docs, go to definition, and the checker's fixes as quick fixes. The service is the new crate `listen-fire-language`, written from scratch over the checker's own results ([docs/contracts/language-service.md](docs/contracts/language-service.md)).

### r-limits

- Drain pools: `lf drain --kinds poll_listen` (or `resume_timer,wake_await,fire_event,fire_callback`, and `cron` for the cron ticks) claims only work of those kinds, so polls and run steps can be drained by separately sized fleets. Both stores and the store wire (`work.claimDue`'s `kinds`) take the filter; the run host contract holds every store to it.
- Provider limits: a module (and a models provider) may declare `limits` in its manifest (`{ scope: credential | module | install | team, calls, per, concurrent }`) and answer `retryAfter`. A new core slot, `limiter`, keeps them: lf and the platform ask it before every module call and model request and wait in process while it refuses. The default, `@lf/memory-limiter`, counts in one process (the 8-requests-in-flight model cap is now `@lf/anthropic`'s declared limit); a limiter shared by many hosts is a module filling the slot over [its wire](docs/contracts/limiter-slot.md). The engine knows nothing of limits.

### r-async

- Embedding the engine in Rust: the typed host interface is always asynchronous, in one shape. Every host trait method returns a future (`HostFuture`; an in-memory host returns `embed::ready(…)`), and `embed::run`, `resume` and `fire` are async. A run starts every request the engine has pending at once and answers each as it lands, in any order, as `lf` does over the JSON route: two 100 ms calls in the arms of an `all(...)` take 100 ms, not 200. Plain futures, no runtime dependency. **Breaking** for an embedder of 0.11.0's synchronous traits (not yet published).
### r-every

- A polled listen's own poll interval is spelled `every: 5m` from language version 5 (`listen to feed { every: 5m } fire seen`); versions 1 to 4 keep `pollIntervalSeconds: 300`, and under 5 that key is `MOV_V5_SPELLING` with the `every` fix. The platform's poll worker and lf both read it; every polled lf module accepts it.

### r-docsite

- A static documentation site built from the repo's handbook, guides and contracts: `pnpm docs:build` writes `site/docs/v5/<page>.html` (anchors stable, URL scheme in `docs/README.md`) and checks its links; the `docs` workflow publishes to GitHub Pages on a `docs-v*` tag or manual run only.

### r-poll

- lf polls a module that declares `poll: { intervalSeconds }`: `lf serve` on the interval, `lf drain` when due (a poll missed while no worker ran is one poll; one worker at a time per listen, under the work queue's lease), `lf run --poll <movement>` at once. The module's checkpoint is kept per listen in either store (no migration); each event runs the listen as a webhook's does. A listen with no webhook source (Granola, Evertrace, Dealroom, Gmail's poll) now fires in lf.
- lf's result check keeps an event's `idempotencyKey` (it dropped it), so a redelivered webhook or poll event runs a listen once.

### r-units

- `cron` and `manual` are run-host units (from language version 5): in every file's scope, already connected, with no import — `listen to manual fire hello`, `listen to cron { schedule: "0 9 * * 1" } fire digest`, the parameter typed `<manual-[:Invocation]->>` / `<cron-[:Tick]->>`. A file's own import or binding of the name replaces the unit; `connect manual` is told to listen by name. Versions 1–4 unchanged. Both checkers, the Rust engine, the platform's listen derivation (trigger rows, Run now) and lf.
- lf: the units are built in (catalog, `lf check`); `lf run <movement>` fires a manual invocation; `lf serve` and `lf drain` fire each cron listen's due tick, a tick missed while no worker ran once on the next drain (the occurrence's receipt keeps it to once across workers). `lf init`'s starter is `listen to manual fire hello`, so init → check → run needs nothing installed.

### r-crates

- The Rust crates are ready to publish (not published): `listen-fire-parser`, `listen-fire-checker`, `listen-fire-engine`, and the facade `listen-fire`, which re-exports them and installs `lf` (`cargo install listen-fire`; crates/lf is that crate, its CLI dependencies behind the default `cli` feature). All four at 0.11.0; `cargo publish --dry-run` of the four together is green. `cargo build -p lf` is now `-p listen-fire`.
- Embedding the engine in Rust: `listen_fire::engine::embed` checks a movement and runs/resumes it on an event, its host families as traits (store, models, judge, files, adapters, modules, secrets, clock and ids, trace) over the same requests the WASM boundary carries. [`examples/rust-embed`](examples/rust-embed) is a toy game loop running a movement when a monster is slain. `embed::resume` takes why the flow is woken (`Wake::Timer` or `Wake::Arrival`: an awaited adapter record or callback call re-enters the await), `embed::fire` runs a called callback's body, and a model, judge, plugin or file read can refuse on the run's budget (`HostFailure::budget`). Real movements (an `ai` call, an extraction, the identity judge, files, a plugin, awaits, callbacks, a join) are run through this typed route and the JSON route in `crates/movement-engine/src/embed/end_to_end.rs`.

### r-embed

- Embedding: a product can let its customers write and run movements in its own process ([docs/embedding.md](docs/embedding.md), [`examples/embed-saas`](examples/embed-saas)). New entry `@listen-fire/engine/public/embed` (the in-process host, adapter introspection, the listen routing table, priced model clients); `RunInput.limits` carries the segment limits from a TypeScript host, and `movement.wasm` is rebuilt so they hold.
- The packages are ready to publish (not published): `@listen-fire/engine` (was `movement-engine`), `@listen-fire/engine-contracts`, `@listen-fire/module-kit`, `@listen-fire/movement-lang`, `@listen-fire/shared`, `@listen-fire/file-text`, `@listen-fire/model-providers` and every `@lf/<module>`, each 0.11.0, built to `dist/` with declarations by `scripts/build-packages.cjs` on `pnpm pack`. Sources still import the old spellings through workspace aliases; `pnpm --filter` takes the new names.
- Merged onto r-boundary: the published `@listen-fire/engine` serves only `public/*` (its `publishConfig.exports`); in the workspace the internals still resolve only under the `movement-engine-internals` condition. The engine's own tests reach internals by relative path, not the old package name.

### tidy-arith

- **From language version 5, arithmetic on a value that may be absent is refused** (`MOV_ABSENT_REQUIRED`): `+ - * / %`, unary `-`, a built-in's number parameter, and `List.sum`/`avg`/`min`/`max` over a list that may hold an absent member. Why: the engine reads an absent value as 0 there, silently. Guard it, `coalesce` it, or `List.compact` the list; the diagnostic writes the guard and the fallback from the operand. Versions 1 to 4 run as before; a move up across 5 is an upgrade warning ([migration guide §18](docs/language/dancing-wren-migration.md#18-arithmetic-needs-a-number-that-is-there)).

### tidy-filternarrow

- **From language version 5, `filter(xs, (x) => x != null)` answers a list of present members**, as TypeScript's inferred type predicate types `xs.filter(x => x != null)`. The narrowing is the function's own test: every `return` that may keep a member must prove it present (`!= null`, `!(x == null)`, a conjunction, a guard clause that returns `false`). So the filtered list clears `MOV_ABSENT_REQUIRED` on `List.sum`/`avg`/`min`/`max`, whose fix now offers this form too. Versions 1 to 4 unchanged ([migration guide §18](docs/language/dancing-wren-migration.md#18-arithmetic-needs-a-number-that-is-there)).

### tidy-rust2

- A third-party store module fills lf's store slot: an externals folder whose `lf-external.yaml` says `kind: core`, `slot: store` and its `command`, named by lf.yaml's `core: { store: <name> }`. lf starts it and speaks the store slot's wire to it, JSON-RPC on its stdin and stdout ([docs/contracts/store-slot.md](docs/contracts/store-slot.md), within adapter protocol 2): the methods `lf --contract-store` serves, plus `store.open` with the module's settings. `lf connect <name>` asks its declared settings and opens it once. `lf --contract-store-slot` serves the project's store slot, so the run host's contract suite runs through a module. The models, judge and files slots still take only a built-in.
- An event with an `idempotencyKey` runs each listen once: a redelivery runs nothing and `lf run` says so. A dry run notes no receipt. The receipts are the SQLite state file's new `event_receipt` table and @lf/postgres-store's migration 2 (`lf.event_receipt`); **a Postgres store needs `lf connect @lf/postgres-store` once** to apply it (lf refuses a schema at version 1 until then).
- The host's models door is served outside `lf serve` too: under `lf run`, `resume` and `drain` a process module's `ctx.models` reaches the models slot (LF_HOST_URL is a loopback listener with the models door alone; a push to it answers 404).

### tidy-rust

- `lf` is built from the Cargo package `lf` (`crates/lf`; was `lf-host`): `cargo build --release -p lf`. `lf --version` prints the crate's version, now 0.11.0 with the packages; the release workflow refuses an `lf-v<version>` tag that names another.
- At most eight model requests are in flight from one `lf` process, as the TypeScript client allowed. `EXTRACTION_OUTPUT_BUDGET=1` (or `true`) switches on the extraction loop guard in `lf` as on the platform: a ceiling sized from the call's input (8,000 to 32,000 tokens) and one continuation.
- A model reply's broken JSON is repaired by a port of the npm `jsonrepair` 3.8.0, held to the TypeScript engine's reading over a corpus of 114 malformed replies. The crate it replaces read 32 of them differently: a truncated list lost its last entry, and a truncated reply with escaped quotes turned into made-up keys.
- Past a segment's wall clock, what is in flight gets five seconds to finish; then a read or a model call is dropped, and a write to an external system is waited for to its end, never cut off half-sent.
- A limit a segment meets (`MOVENG_LIMIT_*`) is never swallowed: a read the engine makes to push a filter down and an await's re-check after parking pass it on, and a `map` or `all` reports it over an earlier member's failure that `onError` could forgive.
- An adapter call's answered `cost` (adapter protocol 2) rides the answer into the engine's ledger (`adapters.call` answers take an optional `cost`), so the cost cap counts it before the segment's next priced call rather than from the next segment.
- @lf/sqlite-store's `path` setting is refused unless it names a file in a folder that exists. `lf connect @lf/judge` and `lf connect @lf/local-files` write no empty entry to the secrets file.

### r-retire

- The Rust binary is now `lf` (Cargo package and bin `lf`, in `crates/lf`; usage text, release workflow, container image and docs follow). The TypeScript `lf` is gone: `apps/cli` is only the test harness that drives the built binary (`LF_BIN`, default `target/debug/lf`). Tests that compared the two were dropped.

### r-boundary

- The platform reaches the engine only through its public entries (`movement-engine/public/*`): 603 internal imports in apps/api (plus apps/cli and model-providers) now name a public entry, the guard's baseline is empty, ESLint refuses an internal import, and the package's `exports` map refuses one at run time. Engine tests still in apps/api reach internals under the test runners' `movement-engine-internals` condition.
- 39 engine-only test suites moved from apps/api into packages/movement-engine (`pnpm test` there); the rest still need the platform and stay.
### r-deploy

- A container image for the Rust `lf` (`deploy/lf/`): `lf serve` for the webhook and callback doors and `lf drain --until-idle --max-seconds N` for workers, on the Postgres store (`LF_STORE_URL`, TLS). A compose file for a local trial and a page on scale-from-zero platforms. `serve` listens on the address `LF_BIND` names (default loopback).
### r-slots

- Core services are modules filling slots. lf.yaml's `core:` names the module per slot (`models` @lf/anthropic, `judge` @lf/judge, `store` @lf/sqlite-store or @lf/postgres-store, `files` @lf/local-files; each slot defaults to the first). `lf connect <core module>` asks its settings and runs its setup: @lf/postgres-store creates and migrates its own `lf` schema and no longer touches the hosted product's tables, and now keeps pull cursors. lf.yaml's `store:` is refused with the way over (`core: { store: … }`); `--store` still names a store outright. The deploy image reads the store's settings from `LF_SECRET__POSTGRES_STORE__*` and runs the setup as a one-shot service.
- Adapter protocol 2, additive: a manifest may declare `kind`/`slot`, `settings` and `hostModels`; requests carry `credentials` (every declared one) and `settings`; answers may carry `cost` (charged to the run's spend, counted by the cost cap); the `credential_refused` code makes the host refresh and retry once; the host's models door (`POST …/adapter/<type>/models`); events carry `idempotencyKey`.
### r-dist

`lf` ships as a download. Tagging `lf-v<version>` builds `lf` for macOS (arm64, x64) and Linux (x64, arm64, static) and attaches the archives and `SHA256SUMS` to a GitHub release (`.github/workflows/lf-release.yml`); `scripts/dist/install.sh` verifies the checksum and installs to `~/.local` (or `--system` for `/usr/local`). `lf init [dir]` scaffolds a starter project (`lf.yaml`, one movement that checks clean, `.gitignore` for `.lf/` and secrets). Built-in modules ride in each archive (`share/lf/modules`, found beside the binary or at `LF_MODULES_DIR`); an external names one as `module: "@lf/dealroom"`. Modules are TypeScript, so running one needs node.
### r-safety

- A segment now has host-set limits with safe defaults: a step budget, one text's size, one list's or map's size, and the result's size; past one the segment ends coded `MOVENG_LIMIT_*`, never forgiven by `onError`. lf reads them from `MOVEMENT_MAX_STEPS`, `MOVEMENT_MAX_TEXT_BYTES`, `MOVEMENT_MAX_COLLECTION_ITEMS`, `MOVEMENT_MAX_RESULT_BYTES`, and keeps a per-segment wall clock (`MOVEMENT_MAX_SEGMENT_SECONDS`, default 900). The table and the network review: [docs/contracts/run-limits.md](docs/contracts/run-limits.md).
- The engine itself refuses a model call once the run has spent its cost cap, so the cap holds on any host.

### lfr-upgrade

- `lf upgrade [--check] [--all]` rewrites a project's movement files by the Rust checker's own fixes, with the TypeScript `lf upgrade`'s output, exit code and resulting file text.

### r-docs

- [Getting started with `lf`](docs/getting-started-lf.md): init, write, connect a module, add a credential, run, serve. The handbook chapters and `examples/lf-acme` already read in the version 5 surface and check clean.

### Language version 5, Dancing Wren: what breaks

- **A field read off text is refused** (`MOV_TEXT_HAS_NO_FIELDS`, from version 5). `t.Name` where
  `t` holds text reads nothing: both engines answer null. Why: a text has no fields, and a read
  that always answers null is a mistake the checker said nothing about. Under 3 and 4 it is a
  warning, and the program runs as before.
- **The everyday spelling outside walk brackets** (`MOV_V5_SPELLING`, with the exact rewrite as
  the diagnostic's fix). Why: code that runs step by step reads like TypeScript, so a model or a
  person writes it right first time, and a walk's brackets read like a query because the source
  system may run them. Core words are lower case (`map filter reduce count first only exists
  coalesce sort members ai fail`); the other built-ins live in namespaces (`UPPER(t)` is
  `Text.upper(t)`, `DATE.TODAY(z)` is `Date.today(z)`, `SUM(xs)` is `List.sum(xs)`); `&& || !
  c ? a : b true false null` replace `AND OR NOT IF … END TRUE FALSE NULL`; `ISNULL(x)` is
  `x == null`, `EXISTS(value)` is `value != null`, `AT(xs, i)` is `xs[i]`; settings go last
  (`map(xs, f, { concurrency: 2 })`, `ai(p, { tier: "careful" })`, `await until(c, { every: 1h
  })`); `ERROR` is `fail`; `movement` is `function`; an `if` condition is parenthesised; an
  adapter is set up with `crm = connect attio using acme { dryRun: true }` and imported by its
  package tag (`` import { `@lf/attio` as attio } from adapters ``). Inside walk brackets the
  words stay CAPS (`WHERE … AND … CONTAINS`), and a field is read through the hop's alias
  (`-[c:Companies WHERE c.Name == n]->`); a bare name there is only ever a variable, so
  `c.Name == Name` compares the field with a variable of the same name. Messages name built-ins in the program's own version's
  spelling. Upgrade with `lf upgrade` or the API's upgrade, which apply every fix, check the
  result under 5, and move the pin only when it is clean. The handbook, the examples and the
  [migration guide](docs/language/dancing-wren-migration.md#2-the-everyday-spelling) show only
  the new spelling.
- **`write … bind` is retired** (`MOV_WRITE_BIND_RETIRED`). Why: the engine kept the
  correspondence in a store no system holds. Store the link in the system that holds it: a field
  the next write finds the record by (`unique by`), or an edge there.
- **`#` hops are retired** (`MOV_META_HOP_RETIRED`): `-[:#name]->`, `-[f:#resources]->`, on a walk,
  a head, a write or match target, or a type's address. Why: there are no meta edges, only the edges
  a system declares. A plugin is a function: `-[:#transform { plugin: … }]->` (refused since 3)
  now shows the call form, `import { p } from plugins` then `out = p(…)`.
- **`delete` only where the system declares it.** `MOV_DELETE_NOT_DECLARED` when the record's type
  does not say `deletable: true` in its describe; `MOV_DELETE_NOT_RECORD` when the target is a
  value, a list, an extracted node, a record the run built, or anything but one stored record.
  Why: each passed the save and failed at run time.
- **`_resources` only on an extraction's result** (`MOV_RESOURCES_NOT_EXTRACTED`). Off a system's
  record, walk the edge it declares to its files, which the message names from the schema: email,
  Gmail and WhatsApp `Attachments`, Slack `Files`, the knowledge graph `Resources`. Why: the
  reserved reference was read through the event's adapter whatever the record's system, and read
  nothing on the systems that had retired its bundle. Under 5 the engine no longer resolves it
  for a system's record.

- **A file is never joined into text** (`MOV_FILE_IN_TEXT`): `"Attached: ${f}"`, or a value that
  may be a file. Why: it joined as `[object Object]`. Its text is `READ(f)`
  (`"${COALESCE(READ(f), "")}"`); the file itself goes into a field that holds files.
- **A write handle's unsent file is not a file** (`MOV_HANDLE_FILE_NOT_SENT`): `READ(h.doc)`, or
  `h.doc` passed where a file is expected, when the write did not send `doc`. Why: the system
  answers with its description of the file, not a file, so `READ` failed at run time. Read the
  record back through its edge to get the file, as a walk read does; a field the write sent stays
  usable.
- **A value that may be a record, handed to a record parameter** (`MOV_CALL_ARG_MAYBE_RECORD`):
  `v = COALESCE(org, "x")` then `hp(r: v)`, an `IF` of a record and text, or a function or closure
  that returns either. Why: TypeScript's `Org | string` is no `Org`, and the engine refuses the
  value at run time. Narrow it to the record with `IS`, handle the case where it is not one, or
  fill the other arm with a record. A union of records alone is one record and still fits. A record with
  `NULL` is a maybe-absent record and fits. Inside an `IS` arm the value is the record (on every
  version, it passes as a position and enters a graph).
- **A value that may be a record, handed to a value parameter** (`MOV_CALL_ARG_MAYBE_RECORD`):
  `f(COALESCE(co, 1))` or `f(IF c THEN co ELSE 1 END)` where `f` takes `<number>`, or a name bound
  to either. Why: TypeScript's `Org | number` is no `number`. Under 3 and 4 the check said nothing,
  and the call ran with the record where the number was typed (a sum over it came out `NaN`), so
  the refusal is new under 5. Under 3 and 4 it is a warning that blocks the move up. Narrow it to
  the record with `IS` and pass a field off it, or fill every arm with a value. A plugin argument
  and a written field already refused it on every version. A built-in's argument that takes a value
  is held to the same rule: `ROUND(COALESCE(co, 1))`, `UPPER(COALESCE(co, "b"))`. Under 3 and 4 the
  built-in ran on the record as it was (`NaN`, `"[OBJECT OBJECT]"`), so there it is a warning too.
- **A call of one of several closures is held to every one of them**: a function or closure
  whose returns hand back different closures (`return made` on one path, `return label` on
  another), then `g = mk()` and `g()`. The call takes only what every closure takes (each arity,
  and an argument that fits each parameter; two closures whose parameters share no argument are
  named, `MOV_CALL_ARG_TYPE`), and its value is any of their returns, so a record a later one hands
  back is refused where it is written (`MOV_WRITE_FIELD_TYPE`). Why: TypeScript calls a union of
  function types this way. Under 3 and 4 the call was typed by the first closure alone and ran on
  whichever it reached (a record written into a text field, a number into a text parameter), so
  under 3 and 4 each is a warning that blocks the move up (`MOV_CALL_ARITY`, `MOV_CALL_ARG_TYPE`,
  `MOV_CALL_CLOSURE_RETURNS`). A declared return type (`): <() => <text>>`) narrows the closures
  to it.
- **A collection op's members are held to its function's parameters** (`MOV_CALL_ARG_TYPE`,
  `MOV_CALL_ARG_MAYBE_RECORD`): `MAP(["a"], (n: <number>) => n)`, or a function by name, under
  `MAP`, `FILTER`, `GROUPBY`, `KEYBY` and `REDUCE` (whose starting value is held to its
  accumulator). Why: the op calls the function with each member, and TypeScript refuses
  `["a"].map((n: number) => n)`. Under 3 and 4 nothing compared them and the op ran with the member
  as it was (a sum over text came out `NaN`), so under 3 and 4 it is a warning that blocks the move
  up. Type the parameter as the members are, or leave it untyped to take their type.
- **A record a `race` arm hands back reads as that record** (and so does a slot of `all`, which
  replaces `parallel`). `AT(r, 0).name`, or `h = AT(r, 0)` then `h.name`, reads the record
  the arm returned, as `AT([a, 2], 0).name` on a list does; `AT(r, 0) == null` is false. Under 4
  and earlier that slot read null while the check accepted the read, and a program pinned there
  still reads null. A move up across 5 warns a read of such a receipt (`MOV_RECEIPT_RECORD_SLOT`).
- **`count(xs)` counts every item of a list, an empty one (null) included**, as TypeScript's
  `.length` does. Why: `count` is the one way to ask a list's length from 5 (`LENGTH(xs)` is
  rewritten to it), and `LENGTH` counted every item. Under 4 and earlier `COUNT` skips empty items,
  and a program pinned there still does. A move up across 5 warns a count of a list that may hold an
  empty item (`MOV_COUNT_COUNTS_EMPTY`). The rewrites `LENGTH(xs)` → `count(xs)` and `EXISTS(xs)` →
  `count(xs) > 0` of a list keep the meaning, and are marked safe to apply automatically.
- **A hop over records the run already holds keeps its ORDER BY and LIMIT**: an extraction's
  entities (`deals-[c:company ORDER BY c.rank]->`), a `node { … }` or `graph { … }` literal's
  entries and the records written onto a local node, in a block head, an expression and `exists`.
  Under 1 to 4 those two were silently not read there (only `exists` read them). Why: a hop means
  the same thing whatever it walks over. A move up across 5 warns each such hop
  (`MOV_IN_MEMORY_HOP_ORDER`): its result may change.
- **`found != null` on the records a block returned says whether it returned any**, as
  `EXISTS(found)` does. Why: from 5 `!= null` is how a program asks what `EXISTS` asked of a
  value. Under 4 and earlier those records always counted as present, so the test was always true,
  and a program pinned there still reads it so. A move up across 5 warns each such test
  (`MOV_PRESENCE_OF_RETURNED`).
- **`parallel` is retired for `all`** (`MOV_PARALLEL_RETIRED`). `all` is the same join with its
  functions passed as arguments, as TypeScript's `Promise.all` takes its promises:
  `r = await parallel([a, b])` is `r = all(a, b)`, which the diagnostic applies for arms written
  down. The answer is the list of what each arm returned, in argument order, so `AT(r, i)` reads
  what the receipt's slot did. It takes `MAP`'s `concurrency` and `onError` as a settings record
  written last (`all(a, b, { concurrency: 2 })`); every arm runs at once without one, and an arm
  whose failure `onError` forgives leaves its slot null. Arms built at run time are rewritten by
  hand, naming each function. The `parallel { … }` block refusal points at `all` under 5.
- **The extraction keyword is retired** (`MOV_EXTRACT_KEYWORD_RETIRED`): `x = extract from [a, b]
  { node c: "…" { … } }`, with its inline node shapes and `through […]` stages. An extraction is
  the call over a declared node shape: `extract(content, Shape, { tier })` for each record the
  content holds, `extractOne(…)` for the one it describes, and a plugin is called as a function
  (the handbook's enrichment example composes them). Why: one way to extract, whose shape is an
  ordinary declaration. The diagnostic's fix declares the tree as `node XShape` (named after the
  binding, numbered past a name the file holds) and writes `x = extractOne([a, b], XShape, {
  tier })`: the one record the keyword's result was, its fields and nodes read as before. It is
  never applied on its own: that record may be absent where the keyword's result never was (a
  field read off it then needs a fallback), an untyped field becomes `<text>`, and the model is
  asked through the call's prompt. A `through […]` stage has no fix, since no composition of
  plugin calls is provably the same: rewrite it as the enrichment example does.
  **The Rust engine no longer runs the keyword on any version** (its code is deleted). A
  version 1–4 automation holding one still runs on the TypeScript engine, by its version,
  exactly as before.
- **A block's walk off a record that may be absent is refused** (`MOV_ABSENT_REQUIRED`, from
  version 5): `found-[c:company]-> { … }` where `found` is an `extractOne(…)` answer, a `match`
  that may find nothing, an unguarded pick (`only(…)`, `first(…)`, `rows[0]`). Why: the run does
  not skip such a block when the record is absent, it fails at the walk ("'found' is nothing, and
  a hop walks from a POSITION"), on every version and both engines; the checker had read it as a
  block that runs zero times. Guard the walk: `if (found != null) { found-[c:company]-> { … } }`.
  Under 1–4 nothing changes (a saved automation runs whenever the record is found); a move up
  across 5 is an upgrade warning, which holds the pin. The write-site refusal of the same records
  no longer offers the block as a way out from 5.
  A guard is any branch that always leaves (`fail(…)`, a `return`, an `if` whose every arm and
  `else` leave): below it the record counts as present, as below `if ISNULL(x) { ERROR(…) }` on
  1–4, and `x != null && …` sees `x` present on the right side. Nothing else narrows.
- **A null test on an extracted `<text>` field is refused for the call's records too**
  (`MOV_PRESENCE_TEST_ON_TEXT`, from version 5): `if (r.title != null)` where `r` is a record
  `extract(…)` or `extractOne(…)` handed back and `title` is `<text>`. Why: a text the model did
  not find is `""`, never absent, so the test always answers the same; the keyword's result has
  been refused since version 2, and versions 3 and 4 let the call's through. Annotate the field
  `<text | null>` to keep the test, or test `r.title != ""`. Under 3 and 4 nothing changes; a
  move up across 5 is an upgrade warning, which holds the pin.
- **`race` and `all` take their arms as arguments** (`MOV_COMBINATOR_ARMS_ARE_ARGUMENTS`):
  `race([q, t])` is `race(q, t)`, which the diagnostic applies. Why: a closure is not data, so there
  is no list of them to pass. A name that is not a function is refused where it is passed
  (`MOV_COMBINATOR_ARM_NOT_FUNCTION`).
- **No `await` on `race` or `all`** (`MOV_COMBINATOR_NO_AWAIT`): `r = await race(q, t)` is
  `r = race(q, t)`, which the diagnostic applies. Why: `await` marks only where the run itself
  parks (a sleep, an until, an answer read with `await FIRST(…)`), and a combinator does not park
  by itself; its arms may, and the run parks where they do. Versions 1 to 4 keep `await race([…])`
  and `await parallel([…])` exactly.
- **A callback's call that leaves its function a parameter open** (`MOV_CALL_ARITY`):
  `callback(() => book("Acme"))` where `book` takes two. Why: `() => f(x)` is a closure that takes
  nothing, so, as in TypeScript, it passes every argument itself; what the platform sends when the
  callback fires is a parameter the closure declares (`callback((d: <date>) => book("Acme", d))`).
  `callback(book)`, a function named bare, still leaves every parameter to the platform. Versions
  1 to 4 keep `callback(book("Acme"))` filling the last parameter at fire time. The diagnostic's
  fix writes the closure from `book`'s own declaration (each open parameter under its name and
  type). It is not applied on its own: both engines refuse to run the old form at fire time, so
  the rewrite turns a run that failed into one that fires.
- **A package of plugins imported without a name** (`MOV_V5_IMPORT_NEEDS_ALIAS`, the fix adds
  one): ``import { `@lf/web` } from plugins``. Why: its members are called through the name after
  `as` (`web.fetchUrl(u)`), and a tag is no name a program can write, so nothing could call them.
- **A record value handed to a plugin's text input** (`MOV_CALL_ARG_MAYBE_RECORD`):
  `research({ context: s })`, or a value that may be one. Why: as TypeScript refuses an object
  for a `string`, a text input takes text. Under 3 and 4 the record was passed through as it was,
  so there it is a warning that blocks the move up.
- **A value that may be one of several records reads only what every one offers**, as a
  TypeScript union. One rule types an `IF`, a `COALESCE`, a function's returns, a list literal's
  members and `MULTI`. Records of one type are that type (`A | A` is `A`). Records of different
  types (People or Companies) read a field every member has as the union of its types, and a field
  one lacks is `MOV_UNKNOWN_PROPERTY`, naming it. No arm is preferred: a field one arm proved present
  is present only when every arm proved it, and a function is no longer typed by its first return.
  Why: each ran unchecked (a missing field read null, or a missing value was written). Under 3 and 4
  what the rule refuses is an upgrade warning.
- **The same rule reaches three more places.** Calling one of several closures hands back the union
  of their records, so a read one record lacks is `MOV_UNKNOWN_PROPERTY`. A walk or a linked write
  off a held list of records (`both = [lead, co]`, then `both-[:Manager]->`) asks every member, so
  an edge one lacks is `MOV_TRAVERSE_UNKNOWN_EDGE` or `MOV_LINKED_UNKNOWN_EDGE`. An `IF` of plain
  values is what either arm may be: `IF c THEN p.Name ELSE p.Email END` may be absent, so a
  required field refuses it (`MOV_ABSENT_REQUIRED`). Why: each was untyped and ran unchecked. Under
  3 and 4 what this refuses is an upgrade warning; a closure value is called only from 5.
- **An undescribed event written into a json field is refused** (from version 5). An event whose system the catalog does not describe is still a record. Written into a json field (whole, inside a value, through a name, or handed back by a closure) it is refused at save (MOV_WRITE_FIELD_TYPE), as a described one is; before, the run wrote the engine's own description of it. A second name for it keeps the read refusal (MOV_EVENT_UNDESCRIBED). Versions 1–4 unchanged.
- **A file-level value holds a value only** (`MOV_FILE_VALUE_RUNS`, from version 5). A call to a function or a plugin (written whole or nested in the value), a write, an extraction, a walk, a wait, a callback or a node there is refused at save. The engines already failed such a run; a file's values are worked out before every run and again on every resume, so a call there would run, and spend, each time. A literal, a built-in's value, a closure and a construction stay.
- **A walk inside an expression off a record that may be absent is refused too** (`MOV_ABSENT_REQUIRED`,
  from version 5): `count(found-[c:company]->)`, `exists(found-[c:company]->)`, a hop read in a write
  field (`found-[c:company]->.name`), a hop in an interpolation or a condition, where `found` is an
  `extractOne(…)` answer, a `match` that may find nothing, an unguarded pick. Why: the run fails at the
  hop when the record is absent, as it does for a block, and the checker said nothing. `exists(found)`
  has no hop and answers false for an absent record, so it is allowed. Guard the walk:
  `if (found != null) { … }`. Under 1–4 nothing changes; a move up across 5 is an upgrade warning,
  which holds the pin.

- **Forms the engine does not run are refused at save** (from version 5; each message names the
  spelling that does run). Why: each passed the check and failed the run.
  - A linked write or match whose target walks more than one edge (`MOV_WRITE_MULTI_HOP`):
    walk to the parent in a block, then write off its alias.
  - A walk with no root, as a block head or in an expression (`MOV_WALK_ROOTLESS`): name the
    record it starts at. Only a rootless `exists(-[…]->)` inside a hop's WHERE or ORDER BY has a
    record to walk from (the one that hop lands on), so it stays, and it now also runs over a
    record the run built (an extraction call's nested record).
  - `unique by` on a write to a declared node (`MOV_WRITE_SHAPE_UNIQUE`): the record lands in
    memory, so there is nothing to find it in.
  - `KG_VALUE(…)` and `KG_EXISTS(…)` (`MOV_KG_QUERY_RETIRED`): walk the graph instead.
  - `await` on a name holding a list of records (`MOV_AWAIT_ON_LIST`): an await parks on one record.
  - A record written as the value of a field that is a relationship (`MOV_WRITE_LINK_FIELD`; before
    5 an info nudge): write off the record, or link the two after the write.
  - A walk off a json value (`MOV_JSON_HAS_NO_EDGES`): a json value has no relationships; read a
    key with a dot.

### Language version 5, Dancing Wren: it runs as Rust does, not as JavaScript did

Version 5 runs only on the Rust engine, so the machinery that copied JavaScript's quirks is gone.
Each line is a difference a version 5 run can show; versions 1 to 4 are unchanged.

- **Numbers print with Rust's shortest digits.** On a 17-digit tie the last digit can differ:
  `TEXT(16086.196899414062)` is `"16086.196899414063"` (JavaScript printed `…062`); both read
  back as the same number. The layout is unchanged (`1e+21`, `1.5e-7`, `0.000001`).
- **Letters and numbers are Rust's.** A FUZZY match's words split on what `char::is_alphanumeric`
  refuses, so a combining vowel sign no longer breaks a word (`हिंदी` is one word; it was `ह` and
  `द`). The CHUNKS entities estimate reads capitals with `char::is_uppercase`.
- **A regex group name is ASCII** (`$`, `_`, letters, digits): `(?<𝒜>.)` is a malformed pattern.
- **ONLY's failure quotes its argument as you wrote it.** `ONLY( [a,  b] )` fails with
  `ONLY([a,  b]) says there is exactly one, and there are 2.` (before, it re-spelled the
  expression in the old formula grammar).
- **LOWER and UPPER use Rust's Unicode tables** (Unicode 17; Node's ICU was 16). Letters Unicode 17
  gave a case now map: `UPPER("ꟓ")` is `"꟒"` (it stayed `"ꟓ"`). `ʕ` is no longer a cased letter, so a
  sigma beside it can lower differently: `LOWER("ΑΣʕ")` is `"αςʕ"` (it was `"ασʕ"`).
- **REGEX_EXTRACT reads whole characters and no Annex B.** `.` matches a whole emoji
  (`REGEX_EXTRACT("x😀y", ".(.)")` is `"😀"`; it was half of it); `\u{1F600}` names one. An octal
  escape (`\1` with no group was U+0001), `\c` without a letter and an unknown letter escape
  (`\p`, `\a`) are malformed patterns, so the call is absent. Escaped punctuation (`\-`, `\@`)
  is still itself. Groups nested past 1,000 deep are malformed (they were handed to TypeScript).
- **A date-time text is ISO 8601 / RFC 3339 only, and no offset means UTC.** `DATETIME("2024-03-05T10:00")`
  is `2024-03-05T10:00:00.000Z` whatever zone the host runs in (it was read in the process's local
  zone). A day the month lacks or the hour 24 is no date-time (`"2026-02-30T00:00Z"` rolled over
  to March 2). A comparison reads only ISO texts as dates: `"item 3" < "item 12"` is false, as
  texts (V8 read both as dates and said true); `true < "9"` no longer orders. Written dates
  (`DATE.PARSE("12 March 2026")`) are read as before.
- **Self-hosting: the engine's `builtins.function` request is gone.** A version 5 run never asks
  the TypeScript standard library for a reading; an unknown function fails the run
  (`MOVENG_RUNTIME: unknown built-in function`).
- **ROUND rounds a half away from zero:** `ROUND(-2.5)` is `-3` (it was `-2`); `ROUND(2.5)` is
  still `3`.
- **A number read from text is a plain decimal.** `NUMBER("0x10")` is absent (it was 16);
  `"0b101"` and `"0o17"` likewise. `"Infinity"`, `".5"` and `"5."` still read.
- **Whitespace is Rust's.** TRIM and a number read from text strip U+0085 and no longer strip
  U+FEFF (`TRIM("﻿ x")` keeps the mark); a regex's `\s` follows suit.
- **Fixed decimals round a tie to even.** A figure with a fixed number of decimals (compact
  numbers, a run's cost in its trace) rounds an exact tie to even: a cost of 0.03125 dollars
  shows `$0.0312` (it showed `$0.0313`).
- **Texts order by code point.** An ORDER BY, SORT or `<` over texts puts `"｡"` (U+FF61) before
  an emoji; JavaScript ordered by UTF-16 unit and put it after.
- **An empty text is no number.** `NUMBER("")` and `NUMBER("  ")` are absent (JavaScript's
  `Number("")` made them 0).
- **Self-hosting: values cross between the engine and its host as plain JSON.** A list is
  `["l", items]` and a map `["o", entries]`, in its own key order. `NaN`, `±Infinity`, `-0` and
  JavaScript's `undefined` cross as `null`; a lone surrogate crosses as U+FFFD. Nothing crosses by
  identity: an adapter that hands back the same object twice hands the engine two equal maps,
  and an object it changes after answering is not seen to change. A built-in function or
  `Object.prototype` no longer crosses; an adapter answering one is refused as any other
  non-JSON value is. A map member holding nothing is left out, as `JSON.stringify` leaves it.
- **A map is a map.** `__proto__` is an ordinary key and name: `{ __proto__: 1 }` holds it, a
  spread copies it, GROUPBY and KEYBY file under it, and a binding, a parameter, a field or a node
  may be called `__proto__` (`MOV_NAME_PROTO` and `MOV_SHAPE_FIELD_PROTO` now apply before
  version 5 only). Reading a key a map lacks is absent, whatever its name: `m.constructor` and
  `m.toString` were JavaScript's built-ins. `TEXT(m)` is `"[object Object]"` whatever keys `m`
  holds (a `toString` key no longer changes it). An extraction reply's field named after a
  built-in (`constructor`) reads as the reply wrote it.
- **A map keeps its keys in the order they were first set**, a number-like key included:
  `{ z: 0, "10": 1, "2": 2 }` lists `z`, `10`, `2` (JavaScript listed `2`, `10`, `z`). TEXT.SERIALISE
  still sorts keys, as texts: `"10"` before `"2"`.

- **A text counts and cuts by character.** `Text.length("😀 smile")` is 7 (it was 8: JavaScript
  counted an emoji's two UTF-16 units). `Text.split(t, "")`, a spread of a text, `Text.chunks`
  and every cut (a trace's 300-character prompt, a value cut at 200, a file bounded for the
  prompt) keep an emoji whole; nothing a run makes holds half of one. Self-hosting: a lone
  surrogate a host's JSON escapes (`"\ud83d"`) is read as U+FFFD, and a parked state, a trace or
  an error no longer writes the `\udXXX` escape back.
- **A field the record lacks reads nothing**, as it does on 1–4. Before, it read null, a value, so
  `node { body: msg.missing }` held a `body`, an `IS` test counted it present, and a write sent
  `body: null`. A field the record holds as null still reads null. For embedders: an
  `adapters.call` answer of nothing is `{}`, with no `result`.
- Not a run difference: the Rust engine's test fixtures for the built-ins, regexes, CHUNKS, file bounds and mixed-key sorts hold Rust's own answers, no longer regenerated from the TypeScript engine.

### Language version 5, Dancing Wren: new

- **`fail("…")` inside an expression**: `coalesce(x, fail("no x"))`, `c ? a : fail("…")`. It
  never returns, so its type is TypeScript's `never`: a choice between it and a value is that
  value (`coalesce(m, fail("…"))` is `m` present), and it fits any type. An `else` arm knows its
  condition false, and the code after a binding whose arm only fails knows what that arm ruled
  out (`y = m != null ? m : fail("…")` proves `m` present below). The run fails with the message
  exactly as the statement `fail("…")` does. Under 4, `ERROR` inside an expression stays
  `MOV_FUNCTION_UNKNOWN`.
- **`sort` by a function key**: `sort(xs, (r) => Text.lower(r.name), { order: "desc" })`. The
  function runs once per member with the member bound to its parameter, so a name inside it is
  never a field read in the member's scope, and an outer variable can never hide a field. The sort
  is stable and a missing key sorts last whichever the order, as `SORT` did. A key that answers a
  record or a value with named parts is refused (`MOV_SORT_NEEDS_KEY`), one that answers several
  values is `MOV_ORDER_KEY_MULTI`, and the one setting is `order` (`MOV_COLLECTION_OP_CONFIG`
  otherwise). The upgrade rewrites ``SORT(xs, `field`)`` to `sort(xs, (r) => r.field)`; the fix
  is marked safe only where no variable named `field` (or `r`) is in scope, because the old key
  read such a variable first.
- **A closure is not data** (`MOV_CLOSURE_NOT_DATA`). A closure lives in a variable (`g = label`,
  a call that answers one), in a parameter, or is passed as an argument to a parameter that takes
  one (`MAP(xs, (x) => …)`, `race(a, b)`, `all(a, b)`, a closure-typed parameter). It is never an
  operand of a value expression: `IF … THEN a ELSE b END` or `COALESCE(a, b)` choosing between
  closures, a comparison, interpolation, arithmetic, `NOT`/`AND`/`OR`, a condition, or a built-in's
  argument that is not its function. Refused: a closure as a list's element, a record or map's value (`{ g: label }`), a field
  written, a spread, a `MAP` whose function returns one, `GROUPBY` or `KEYBY` over closures, a
  `race` or `all` arm that returns one, and a type whose list element or record key is a closure
  (`<() => <text>>[]`, `<{ run: <() => <text>> }>`). There are no methods: a dot on a record or
  map always reads a field, and `box.g()` is `MOV_FUNCTION_UNKNOWN`, as `o.nope()` is. Under 4 a
  closure is no value at all, and a closure written in a list stays `MOV_EXPR_CLOSURE_POSITION`.
- **A value that is a closure is called**: a bound closure (`g = () => …` then `g()`), a function
  declared with a name read as a value (`g = made`, `() => made`, `return made`), a closure a call
  returns, or a closure-typed parameter. The call's type is what the closure returns, records
  included, so the record-in-data rules see a record it hands back. A value that may not be a closure, or whose type nothing shows, is refused where
  it is called (`MOV_CALL_NOT_MOVEMENT`). A body that is one call, `(f) => f()`, returns the call:
  a callee that waits parks the run, and one that returns nothing makes the closure return
  nothing. A body that is a combinator, `() => all(f, g)`, returns its answer.
- **A closure's type is written `<(params) => <return>>`**, TypeScript's function type:
  `handler: <(c: <Company>) => <text>>`, or a declared return. A closure-typed parameter is called.
  A closure fits the type with contravariant parameters (fewer is fine) and covariant returns
  (`MOV_CALL_ARG_TYPE` otherwise), and one written in place is an argument, its parameters typed by
  the type. Under 4 it does not parse.
- Adapter protocol: a type's describe may declare `deletable: true` (optional; absent means no).
  Attio, Affinity, Airtable, Evertrace (not signals), the knowledge graph and Valuations declare it
  where they delete. No protocol version bump: the field is additive, but under language version
  5 a remote adapter that does not declare it has every `delete` refused.
- The knowledge graph's `Resources` edge is walked by its name on every version
  (`c-[f:Resources]-> { … f.URL … }`), its landing typed with `Name`, `URL` and `Type`. The
  adapter matches it by its reserved address, so a team's ontology edge named `Resources` stays
  the ontology's.

- `-[f:_resources]->` reads off a record an extraction call found (`extract`, `extractOne`), and
  off its nested records: the content the call read, a FILE resource per file and a TEXT one per
  text. Before, the checker refused it. A paused run keeps them (park state: a `nodePosition` may
  carry `resources`).
- A built-in call on a line by itself (`Text.upper(x)`) parses, and the checker reports it as a
  value nothing reads, instead of a parse error.
- A node declared or written inline with a field or nested node named `__proto__` checks: the
  TypeScript checker threw on it.

### Language version 5, Dancing Wren: where it runs, and pauses

- **A run's engine is its pinned language version, with no fallback.** Version 5 and later run on
  the Rust engine, 1 to 4 on the TypeScript engine. The Rust engine refuses a run pinned below 5
  by name (`language_version_runs_on_typescript`) before it asks anything, and the TypeScript
  engine no longer runs version 5.
- **The checker is the one gate.** The Rust engine no longer screens a program before it runs
  (admission is gone). A construct it does not run fails the run where it is met
  (`MOVENG_UNSUPPORTED`, naming the reason), possibly after earlier writes; a checked program that
  reaches one is a checker or engine bug, and a test runs every version 5 program in the repository
  to catch it.
- A parked state the Rust engine cannot read fails its resume, naming why. A version 5 run the
  TypeScript engine parked (under the old emergency switch) cannot resume and fails saying so; a
  version 4 run a Rust park left resumes on the TypeScript engine.
- The Rust engine runs an extraction call's written `model` when the run carries no model list (a
  custom embedder), instead of refusing it: the checker held the model to nothing, so the host's
  model call answers for it.
- A host in any process zone runs version 5 alike: a date-time with no offset is UTC, so the shim
  sends no zone, and a process under a zone `Intl` cannot name (`TZ=GMT+3`) no longer fails its runs.
- **A paused version 5 run resumes on the library text it paused with.** Before, a resumed run read the libraries it imports from the team's saved files as they were at the resume, so an edit while it waited reached the rest of the run (code already parked kept its own copy). Now the pause pins every library the run linked, and the whole resumed run reads those texts. The movement's own text was already pinned to its version. Versions 1–4 are unchanged.
- **Park state contract version 2** (docs/contracts/park-state.md), written and read only by the Rust engine (language version 5 on). A paused run keeps all of its run state as before; code (a closure, a kept walk, a body-local node declaration, a run-time arm) is named by its place in the pinned program instead of carried as its syntax tree, and a collection op by its span. The TypeScript engine (versions 1–4) writes and reads version 1, and refuses a version 2 state by name. No version 2 state predates this (version 5 is unreleased).
- **Library texts a pause pins are kept once, by hash.** Self-hosted Postgres gains `automations.park_library_source` (migration `20261016_120000_park_library_source`); `lf` gains a `park_library_source` table in its state file. An embedder may serve the new optional host family `park.sources` (`save`, `load`); without it, a pause carries each library's text itself.
- `lf` refuses a project, or a parked run, pinned below version 5, saying to run `lf upgrade`.
- Self-hosting: `MOVEMENT_ENGINE`, `MOVEMENT_ENGINE_FALLBACK`, `MOVEMENT_ENGINE_DRY_RUN_EVERY` and
  `MOVEMENT_ENGINE_V5_ON_TS` are retired, and boot refuses any of them set. The admission dry run,
  its daily roll-up and `pnpm engine:refusals` are gone. `GET /api/v1/system/engine-stats` answers
  only the Rust segments' counters.
- Self-hosting: the `trigger_run.engine_reason` column is dropped (it was always null), by an
  ordinary migration operators run normally; the operator run views no longer carry
  `engineReason`. `engine` stays.
- For embedders: `movement.wasm` no longer exports `eval_expression`, and `movement-lang` no longer
  exports `callEvalExpression`.
- **The Rust engine runs forms it used to refuse as unsupported:**
  - a walk off a name holding a value starts from the records it holds: one record is itself, a
    list is each of its records, and anything else adds nothing to walk from (so a walk off a value
    that found nothing counts 0, and `exists` is false);
  - a walk from a callback inside an expression (`count(cb-[k:Called]->)`), reading the calls
    recorded so far, as a block over the callback does;
  - an `await` on an edge of a record the run read rather than wrote (the event, a walk's landing,
    or one record a value holds), asked of that record's system by its own id;
  - a kept (`lazy`) walk read as a bare value (`count(people)`): the records it lands on at that
    read, across a pause too;
  - the event read as a bare value (`coalesce(msg, r)`): the record that fired the run.
- **Endings that depend on what the system answers are run failures** (`MOVENG_RUNTIME`), not
  refusals by construct: an `await` on a system that cannot be awaited, or on a value holding
  nothing; an integration function such as `DOMAIN_OF()` written to a field whose system does not
  offer it; a collection op over a value that read as empty.
- **A host answer of the wrong shape ends the run with a coded runtime error** naming the host call
  and what was wrong (for example "the host's lookup.resolveActingUser answered something
  malformed: expected the principal's `id` as text, got nothing"). Before, the run ended with a raw
  JavaScript error. Covered: the acting user, a plugin's result (a `records` list must hold
  objects), a callback's calls, an awaitable adapter's resolution, a refetched record, and a file
  reader's `unreadable` reason.
- A paused run whose saved state names code the program does not hold (or a library it does not
  link) fails its resume up front, before anything runs (`resume_state_code_does_not_read`).
  Before, it failed partway through.
- A run whose host names a function taking a value as its entry fails saying the function is a
  callee, no longer that the checker should have caught it.
- The `unreproduced: true` marker beside the Rust engine's own refusals is gone: nothing read it.
  Such a refusal still ends the run as `MOVENG_UNSUPPORTED`, never forgiven by `onError`.
- The dev loop's scripts and fixtures that ship movement source (`pnpm dev:whatsapp setup`,
  `dev:airtable`, `dev:dealroom`, `dev:granola`, `dev:telegram`, `dev:gmail`, `dev:evertrace`, the
  `verify_*` probes, the `.mvt` fixtures) are written in the version 5 spelling.

### Self-hosting: the bundled object store is SeaweedFS (action needed if you used the bundled MinIO)

- **The compose bundle's object store is now [SeaweedFS](https://github.com/seaweedfs/seaweedfs)
  (`chrislusf/seaweedfs:4.48`, Apache-2.0), not MinIO.** Why: MinIO no longer publishes container
  images, so every pull of `minio/minio` — including the tag the bundle pinned — is refused, and a
  fresh installation could not start its file store. The service is `objectstore` on a new volume,
  `objectstoredata`; its profile is `objectstore`, and `minio` in `COMPOSE_PROFILES` still starts it.
  Setting `AWS_S3_ENDPOINT` parks it exactly as before. Nothing changes for an installation that
  names its own object store.
- **If your installation used the bundled MinIO, its files stay in the `miniodata` volume and the
  upgraded installation does not see them until you act.** Nothing deletes that volume (the compose
  file no longer names it, so not even `down -v` reaches it). Two safe options, both through the new
  `deploy/legacy-minio.yml` override, which runs your old MinIO from the image already on your
  machine: **(a)** keep MinIO as your own store — add the override to `COMPOSE_FILE` and point
  `AWS_S3_ENDPOINT=http://minio:9000` and the other `AWS_*` values at it; or **(b)** copy the bucket
  into SeaweedFS once — `docker compose -f docker-compose.yml -f legacy-minio.yml run --rm
  copy-from-minio` (rclone copy + check, keys unchanged, MinIO only read) — then remove the old
  volume by hand when you are satisfied. The exact steps are in deploy/SELF_HOSTING.md, "Upgrading
  from the bundled MinIO".
- **`./up.sh` now refuses to start** when the bundled store is in use, `<project>_miniodata` exists
  and `<project>_objectstoredata` does not, naming the two paths above; `--fresh-objectstore` (or
  `LF_FRESH_OBJECTSTORE=1`) is the explicit opt-in to an empty store. A bare `docker compose up`
  is not blocked (containers cannot see host volumes) but logs a WARNING when the config volume
  holds `minio_password`. The copy's check is `rclone check --one-way --size-only`.
- The bundled store's credential is a new file in the config volume, `objectstore_password`;
  `minio_password` is left where it is for option (a) and the copy.

### lfr-llm

- **The Rust `lf` calls models.** `lf-host` serves the engine's `ai(...)` and extraction model
  requests on the `anthropic` credential in the secrets file (`api_key`, and `base_url` for another
  endpoint speaking the Messages API; `https://` endpoints work, so the default `api.anthropic.com`
  is reached directly). Each call is priced from the same table the TypeScript `lf` reads
  (`packages/movement-engine/lib/models/prices.json`) and charged to its run under `model:<name>`,
  to the microdollar the TypeScript `lf` charges; a model with no price warns once and counts as
  free. A reply cut off at the output ceiling is continued, one that spent the ceiling thinking is
  asked again one effort lower, and a failed request is retried with the TypeScript `lf`'s backoff,
  except that a 4xx other than 408, 409 and 429 is not retried. The identity judge is still
  declined, as in the TypeScript `lf`.

### Security

- WhatsApp deliveries to a subscription's own webhook address (`/api/public/webhook-sync/inbound_whatsapp/...`)
  are now checked the way Meta signs them: the `X-Hub-Signature-256` header, keyed with
  `WHATSAPP_WEBHOOK_SECRET`, the same secret the main WhatsApp address uses. A missing or wrong
  signature, or no `WHATSAPP_WEBHOOK_SECRET` set at all, gets a 401 and nothing is delivered. Set
  `WHATSAPP_WEBHOOK_SECRET` if you point Meta at a subscription address. The main WhatsApp address
  also now answers a signed delivery for some other Meta product with 200 instead of leaving the
  request hanging.
- A credential is never a value, on every language version (`MOV_CREDENTIAL_NOT_A_VALUE`). Its name
  is allowed only as the `credentials:` argument where an integration is set up; the host resolves
  it there. Every other use is refused when you save: bound to a name, read with a dot, put in a
  string or a prompt, compared (with a null test too), passed to a function or a plugin, returned,
  or written into a field. Why: it is a security boundary, and every such use already failed at
  run time. The engine also stops answering a null test on a credential without reading it.
  `MOVEMENT_ENGINE=rust` does the same. The Rust engine also no longer hands out the name of the
  credential an integration was set up with, should an integration ever be held as a value.

### Changed

- The API's WebAssembly artifact (`movement.wasm`) is 1,271,541 bytes gzipped, down from
  1,527,856: the Rust engine runs only version 5 and later, so what it kept to answer as the
  TypeScript engine does is gone (admission, the expression-evaluation export, syntax trees in
  parked state). That is under CI's failure line of 1,572,864 bytes (1.5 MiB) by 301,323 bytes.
  The browser's parser artifact (`movement_parser.wasm`) is 362,824 bytes gzipped.
- **A program that runs on the Rust engine is checked by the Rust checker.** Every run on the Rust
  engine (an automation pinned to version 5 or later, any run under `MOVEMENT_ENGINE=rust`, every
  `lf` run, and their resumes) is checked inside the engine, with no `check.program` request to the
  host; saving, validating, upgrading and the deploy check of a movement pinned to version 5 or
  later use the Rust checker too, and so does `lf check`, so an author sees exactly the diagnostics
  the run enforces. Versions 1 to 4 keep the TypeScript checker, as do the editor's live
  diagnostics and completions for now. The two checkers give the same diagnostics, in the same
  order, on the whole versions 1 to 5 corpus. Nothing to set.
- **An automation runs on the engine its language version runs on.** `MOVEMENT_ENGINE` now defaults
  to `by-version` (was `ts`): an automation pinned to version 5 runs on the Rust engine, one pinned
  to 1 to 4 on the TypeScript engine, as before. A version-5 run the Rust engine refuses fails with
  the reason rather than quietly running on TypeScript. A run keeps its engine for its whole life:
  a parked run resumes on the engine its row's `engine` names. `MOVEMENT_ENGINE_V5_ON_TS` (new,
  optional, `false`) is the emergency switch: `true` runs new version-5 runs on the TypeScript
  engine (a run the Rust engine parked still resumes there). Why: version 5 is the Rust engine's
  language, and the TypeScript engine goes once nothing is pinned below 5. `rust` and `ts` still
  force one engine for every version, for testing. Boot now refuses `MOVEMENT_ENGINE_FALLBACK` set
  beside anything but `MOVEMENT_ENGINE=rust`, and the switch beside `rust` or `ts`. The admission
  dry run now counts only version-5 runs the TypeScript engine runs (every run under `ts`).
  Version-5 runs parked before this release were recorded as engine `ts` and finish on the
  TypeScript engine, so operators will see some version-5 runs on TypeScript after the upgrade.
  A version 1 to 4 run always resumes on TypeScript, which reads a Rust engine's parks.
- `MOVEMENT_ENGINE=rust` speaks language version 5 as the TypeScript engine does: a `_resources`
  walk off a system's record fails with the same error under 5 (versions 1 to 4 read it as before),
  the knowledge graph's `Resources` edge is walked by its reserved address on every version, and a
  catalog that declares a type `deletable` or an edge `resources` loads in the Rust engine. It runs
  version 5's `all(f, g, { concurrency, onError })` and `race(f, g)` whole, with the same parks and
  traces as the TypeScript engine: `concurrency` bounds how many arms run at once (an arm that waits
  frees its place), and `onError` `warn` or `ignore` leaves a failing arm's slot null, before or
  after a wait.
- `MOVEMENT_ENGINE_FALLBACK` (new, optional): `ts`, the default, runs on the TypeScript engine a run
  `MOVEMENT_ENGINE=rust` sends to Rust and Rust refuses, as before; `none` fails that run with the
  refusal's reason instead, and needs `MOVEMENT_ENGINE=rust` (boot refuses it otherwise). Under
  `none` a resume that answers a question (`resume_answer`) or defers a race's settlement
  (`resume_defers_race_settlement`) fails too, so set it only once the refusals report is empty,
  resume reasons included. Every automation run's row now records `engine` (`ts` or `rust`, for its
  latest segment) and `engine_reason` (the first reason the Rust engine's admission gave for not
  running it, `admitted` when it would take it or ran it, `shim_fault` when the Rust engine faulted
  in the shim, or `ended_at_check` when the run failed its check before either engine ran it,
  neither of which is an admission reason; empty when the dry run was skipped or faulted), shown in
  the operator run views; a deploy applies the new columns, null on earlier runs.
- `MOVEMENT_ENGINE=rust` runs more automations whole instead of handing them to the TypeScript
  engine: `@user_*` and `@actor_*` keys, an integration's field functions, `AI()`, `FILE()` and
  `READ()`, `IS <Declaration>` of a system's record, a records-output plugin's call and every plugin
  argument form, closures called by name, the extraction call (`extract(…)`, `extractOne(…)`), calls
  written inside an expression (a closure's, a plugin's, an extraction's), `ONLY` of any expression,
  `write m.k { … }`, collection ops with `concurrency`, and the file scope as the TypeScript reads
  it. The deployment's `EXTRACTION_TIERS` now reaches the Rust engine too, as run input, so a tier's
  model and effort are the same on both engines. New refusal reasons that can appear in a run's
  `engine_reason`: `nested_movement_call`, `nested_call_form`, `extract_call_shape`,
  `extract_call_settings`. Nothing to set.
- An extraction call's `model` is held at run time to the models this deployment reaches, the list
  the editor and the save already check it against, on both engines. A run whose saved catalog
  carried no model list could name a model the code knows but this deployment has no credentials
  for, pass, and fail at the provider; it now fails before the call, naming the models this
  deployment reaches. Nothing to set.
- A parked run's reason is no longer limited to a fixed list at the database: the core keeps
  `timer`, `await` and `limit`, and a unit (no unit writes its own reason yet; `ask` was a legacy
  value) may park under any other non-empty reason. The column loses its default of `ask` (migration
  `park_reason_unit_owned`). Rows already parked as `ask` are untouched. Nothing to do beyond the
  normal migrate step.
- Automations background work (cron, polls, timer resumes, inbound dispatch, await wakes,
  housekeeping) now runs from the `automations.work` table through one `drain` worker. Deployments
  may run it as an in-process loop (default) or tick it externally
  (`AUTOMATIONS_DRAIN_MODE=external` + `POST /api/v1/system/automations/drain`, body capped at
  `limit` 100 and `maxPasses` 50). The boot-time orphan sweep is replaced by lease expiry plus a
  sweep every 30 seconds that fails a run whose process died mid-step, with its inbound event.
  Events within one inbound delivery may now run concurrently or out of order. In external mode only
  the tick drains; a door enqueues without draining. Each tick records the drain's pulse on
  `/healthz/workers`, and the boot log names the drain mode.
- Automations may run as several instances at once, in either drain mode. The automations advisory
  lock is gone: every entry into a run (its first firing, a wake, a callback body, a timer, an
  operator's resume or abort) holds that run's own lease, a row lease on `trigger_run` (new columns
  `lease_owner`, `lease_until`, `lease_token`; migration `per-run-lease`), so two instances never
  step one run at once. A lease lapses a minute after its holder stops renewing it. A run another
  instance is stepping is retried rather than failed: a wake looks again two seconds later, two
  seconds more each time it finds the run busy (at most thirty), without counting as a failed
  attempt, a timer looks again five seconds later, a callback tap is recorded and answered `202` and
  its body runs from a queued `fire_callback` work row once the run is free, and resuming a paused
  run answers `409` (tRPC `CONFLICT`) to be retried. Every recorded tap writes its body's
  `fire_callback` row in the same transaction as the call, so a failure after a tap is recorded can
  no longer lose its body; a tap whose row cannot be written is not recorded, and the door's error
  may be retried. A body is marked as started before it runs, so it runs at most once: a crash part
  way through leaves that body incomplete rather than running its writes twice. A call is seen by
  `cb-[:Called]->`, and resolves an `await` on it, only once its body has started, so the awaiting
  branch never runs ahead of the body. Aborting a parked run while another instance resumes it
  stamps the cancel for that resume to settle; the periodic sweep settles a stamp that resume
  missed, whatever the run is parked on (it used to cover timer parks only). The external drain tick
  (`POST /api/v1/system/automations/drain`) answers on any instance and ticks may overlap; the `503
  not_lock_holder` answer is gone. The drain result gains `deferred`: rows released for a later
  retry because their run was busy. A segment that loses its run lease (it could not renew it within
  a minute) stops at its next statement, recording and settling nothing, since another instance may
  hold the run; the statement it was in has already run, so its effects can land twice when the new
  holder runs it again. A segment checks its lease again before it settles anything, so one whose
  lease lapsed during its last statement settles nothing either. Its lease fences its writes to the
  run's parked state: once another instance holds the run, the stopped segment can no longer write a
  park row, finish or drop a leaf, clear the run's parked rows and joins, or set the run's status
  (parked, or its terminal status). A lost lease is never forgiven by a collection op's `onError`. A
  first firing stopped this way notes why on its run for the orphan sweep; run status reads (REST
  `run-status`, `listRuns`, `inspectRun`, the run views) report that note as the failure reason only
  once the run has failed. A `parked_run` leaf being resumed is now `resuming`; one left so by a
  dead instance is parked again once its lease lapses. The other units' loops still take their lock,
  so they still run on one instance.
- The five-second await poll is gone. Answering or cancelling a question now wakes the run waiting
  on it directly, through a queued wake that survives a restart. A sweep every 30 seconds wakes runs
  still parked on a closed question whose wake was lost. A fired callback also queues a wake 30
  seconds out, so a run waiting on it still resumes if the process dies before its normal wake. A
  composed deployment that never registers its in-process ask notifier logs an error on each answer,
  and runs waiting on answered questions then resume only through that 30-second sweep. Leftover
  rows of the retired `await_resume_sweep` work kind are deleted at boot.
- Remote adapters speak adapter protocol 2. Breaking for anyone who built one: requests carry
  `protocolVersion: "2"` and a server answers its `manifest` with `protocolVersion: 2`; installing
  asks the server and refuses anything older. Names on the wire are the natural display names.
  Params are validated, and a mismatch answers `bad_request` naming the path. A remote adapter can
  now make an automation wait on its system (`resolveAwait`, `wakeKeys`), push to two new doors with
  its install's own secret (`POST /api/public/adapter/<type>/emit` for new events, `/wake` to resume
  waiting runs; the optional `x-listen-fire-team` header picks the team when one secret serves
  several), page large collections (`iterateRelatedPage`), and move files by URL. A remote's webhook
  subscription must return a secret, and deliveries are signed in `x-listen-fire-signature`. The
  contract is [`docs/adapter-protocol.md`](docs/adapter-protocol.md); the dev loop's fake CRM is the
  reference adapter.
- Identity writes are now serialised across runs, not only within one. Two runs, in one process or
  several, no longer both create the same record. An identity write (`unique by`) takes a Postgres
  advisory lock on its record type in the team (one system, one record type), held for that write's
  find-then-create and released after it. The cost: identity writes to one record type in a team run
  one at a time across all runs. Updates, deletes, links and bound writes lock their own record,
  edge or binding the same way. A write waits up to `MOVEMENT_WRITE_LOCK_TIMEOUT_MS` (new, optional,
  default 60000) for another run's lock, then fails the step with `write lock timeout: <name>`; two
  runs that each hold what the other wants fail this way rather than hang. Each running segment that
  writes holds one database connection of its own for its locks, outside the shared pool, so size
  `max_connections` for one per in-flight segment (see "Automations" in `deploy/SELF_HOSTING.md`).
  Test runs lock in memory, so they never wait on a live firing.
- A resumed run whose adapter has been uninstalled, or whose credential is gone or now serves
  another system, fails naming the instance (`instance <system>(credentials: <name>) is not in the
  catalog snapshot`).
- For embedders: the movement engine reaches everything outside the program through one
  `EngineHost`: adapters, model calls, parking (with record bindings), the trace, cancellation,
  files, acting-user lookup and write locks. A run takes a `CatalogSnapshot`, the team's catalog as
  plain JSON, rather than a live catalog. `makeTestHost` builds an in-memory host for tests. See
  [`docs/engine-host.md`](docs/engine-host.md).

- Remote adapters: every call Listen-Fire makes to a remote adapter now carries `x-listen-fire-team:
  <team id>`, so a server serving several teams knows which install is calling. The push doors
  (`emit`, `wake`) refuse a body over 1 MB with 413 (the limit was 25 MB).
- A remote adapter may no longer take a slug that a built-in adapter answers to (its slug, trigger
  kinds or aliases, in any casing), nor `callback` or `ask`. Installing one is refused, the push
  doors answer 401 for it, and the webhook door never routes to it. An existing install with such a
  slug was already shadowed by the built-in at resolution; it now also stops receiving pushes.
- The webhook door queues a delivery's await wakes before it answers 200. When the adapter's wake
  keys cannot be read, or their wakes cannot be queued, the door answers 500 after the delivery's
  events are receipted and queued, so the sender's retry re-attempts the wakes without running the
  events twice. It used to log the failure and answer 200, losing the wakes.
- For embedders: `EngineHost.park` gains `wake({ segmentId, adapterType, correlationKey })`, and
  `ParkSink.commitAwaitPark` no longer takes a `resolvesNow` closure. The engine re-checks an await
  itself once the park is durable and calls `park.wake` when it already resolved, so every host call
  carries plain data.
- For embedders: the engine host boundary is JSON-complete. Every method of every `EngineHost`
  family takes one JSON request and answers one awaited JSON answer, and
  [`docs/engine-host.md`](docs/engine-host.md) is now the frozen contract, method by method (shapes,
  errors, idempotency, what the host persists, which families are optional). A test round-trips
  every method through JSON and holds the method set to the document. By family:
  - `segment`: new. `open({ runId?, teamId, languageVersion })` answers `{ segmentId }`; `close({
    segmentId })` answers what the segment's adapter calls spent.
  - `adapters`: the engine holds no live adapter. `resolve` answers the instance as data and an
    opaque id; `call({ segmentId, instance, method, args })` answers `{ result }` or `{ error }`. An
    adapter failure carries its `name` and a `detail` (`{ status?, code? }`), and the host logs the
    original at warn. `resolveFileRef` is not callable: bytes stay on the host. Credential ids are
    run input (`credentialIds`).
  - `llm` and `files.resolveFileText`: every priced call takes the run's `budget` and answers its
    `cost`, or a `budget` refusal as data. `arbitrateEntities` answers `{ index, judgeUnavailable?
    }` in place of a callback. A plugin's arguments, output and pricing come from the catalog
    snapshot.
  - `park`: a timer's `wakeAt` and a callback's `expiresAt` are ISO 8601 strings.
  - `control`: `suspendWhen` is gone (a run takes `suspendAt` addresses as input), and the cancel
    gate's reason no longer crosses.
  - `files`: `resolveFile` is gone (imports resolve from the snapshot); files cross as descriptors
    only.
  - `lookup`: `resolveActingUser` names the source instance and the event; the host asks the source
    for actor candidates itself.
  - `locks`: `acquire({ segmentId, names })` answers a token; `release({ segmentId, token })`.
  - `trace`: new. `append({ segmentId, entries })` as the run goes.
  - `makeTestHost` and `makeFakeParkSink` moved to `movement_engine/test_host.ts`.
  - Every call names its segment: `segmentId` is on every request but `segment.open`'s
    (`control.cancel.cancelled({ segmentId })`, `park.callbacks.calls({ segmentId, callbackId })`),
    and the host answers each for the run and team the segment was opened for, so `teamId` is gone
    from `adapters.resolve`, `park.wake`, `park.bindings` and `lookup.resolveActingUser`.
    `adapters.resolve` answers one instance per resolution (system, credential, construction args,
    rehearsal) within a segment, and refuses a segment that is not open. `makeTestHost`'s default
    `park.wake` records each wake with the segment's team.
- For embedders: the five contracts the movement core speaks are written down under
  [`docs/contracts/`](docs/contracts/README.md), each with an integer version of its own and an
  index of what this release supports. The engine host contract moved there as `host-families.md`,
  and the adapter protocol as `adapter-protocol.md`. Two of them now carry their version on the
  wire, and an unsupported version is refused, naming the contract, the version and the supported
  set:
  - The catalog snapshot carries `contractVersion` (version 1). Both readers refuse another version;
    a snapshot without one reads as version 1.
  - When the web app and the API deploy separately, deploy the web app first. A browser still
    running an older bundle has a strict catalog reader that refuses a snapshot carrying
    `contractVersion`, so its editor cannot check until the page is reloaded.
  - `segment.open` carries `hostFamiliesVersion` (version 1). Both of this repository's hosts refuse
    an open under another version, or under none, before opening anything. Breaking for an
    embedder's host: it receives the new field.
  - `lookup.resolveActingUser` answers a principal, `{ principal: { id, display? }, email? }`, in
    place of a team user `{ id, email, name? }`. `@user_id` reads the principal's id, `@user_name`
    its display, and `@user_email` the email, which only a host that has one supplies; without it
    `@user_email` reads as absent. Saved automations are unchanged: this repository's host supplies
    all three as before.
- For embedders: two conformance kits. The host kit is every distinct run of the engine's v1 and v2
  test corpora, recorded at the host boundary (input, each request and its answer, the result) and
  replayable against any engine and host; ours replay on the TypeScript engine, the Rust engine and
  over an HTTP host double. The language kit replays a checks corpus against the checker: `pnpm
  language:conformance <checks.json>`. See "Conformance kits" in
  [`docs/contracts/README.md`](docs/contracts/README.md).
- For embedders: our checks corpus is no longer a file in the repository. The pin holds each
  program's hash, not its text, so `pnpm checks:corpus` in `packages/movement-lang` harvests the
  texts from the tests and writes the corpus to `target/checks/checks.json`; replay that file. The
  corpus format, and replaying your own, are unchanged.
- For embedders: an engine host must serve `clock.now` and `ids.mint`. They are required families of
  host families version 1: the engine reads no wall clock and mints no random id of its own, and a
  host that lacks either is refused before `segment.open`, naming the missing methods. See
  [`docs/contracts/host-families.md`](docs/contracts/host-families.md).
- For adapter vendors: `pnpm adapter:conformance --url <server> --auth bearer|secret` checks a
  remote adapter server against adapter protocol 2 without a Listen-Fire stack or a database. It
  prints `PASS`, `FAIL` or `SKIP` per check and exits 1 on any `FAIL`. See "Build your first
  adapter" in [`docs/contracts/adapter-protocol.md`](docs/contracts/adapter-protocol.md).

- The movement parser is implemented in Rust and loaded as WebAssembly; the TypeScript grammar is
  removed. Browser callers await `initParser()` before parsing. Two parses differ, under every
  language version:
  - Nesting deeper than 128 levels is refused with "nesting too deep". Statements and expressions
    are bounded separately: statements count their own levels, and each expression counts its own
    from zero. It used to be accepted. Much deeper nesting would overflow the WebAssembly parser's
    stack; real automations nest a few levels.
  - An expression error naming an unrecognised character outside the Basic Multilingual Plane (an
    emoji, say) now quotes the whole character. It used to quote half of it.

- Movement-language expression lowering is Rust; the TypeScript lowering is deleted.
- The checker's catalog and type-model core is Rust, behind `catalog_query`, held to the TypeScript
  by a differential.
- Added a checker conformance corpus (`checks.json` and snapshots) that pins diagnostics across the
  checker port.
- `constructor`-style keys (`constructor`, `__proto__`) no longer lower as properties.
- Chains over 1,024 members are refused ("chain too long"). A resource limit, not a language rule,
  so no language-version conditional (same precedent as the 128 nesting limit).
- Deep nesting is refused at the limits: 128 for parse, 2,048 for JSON reads, 256 for typed catalog
  reads. Resource limits, not language rules, so no language-version conditional.
- The movement engine has a second implementation, in Rust (`crates/movement-engine`), behind
  `MOVEMENT_ENGINE` (new, optional): `ts`, the default, runs every movement on the TypeScript engine
  as before; `rust` runs on the Rust engine every run it can run whole, and the rest on TypeScript.
  Any other value fails startup. Under `rust` it runs reads of the event and of values, bindings,
  `if`, `return`, the built-ins, writes (with `unique by`, a `WHERE` on the target, off a traversed
  record, in place on one), `match`, `link`, `unlink`, `delete`, node and graph literals, traversal
  blocks of one hop (nested, bound, with `WHERE`, `ORDER BY` and `LIMIT`), `sleep` with its resume,
  and a pause at the run's cost cap, the extraction keyword (`x = extract from […] { tree }`,
  without a tier: its model calls, `through` stages, fenced children, files and resources, heads
  over what it yielded) and a plugin's plain call (of a plugin declaring a value or a record),
  walks, folds (`FIRST`, `COUNT`, `SORT`, …), `EXISTS` and `IS` tests in an expression, a record
  named twice and `ERROR(…)`, and hands a run back before any effect when it needs more (a pause or
  a cost cap inside a block stays on TypeScript, which joins a fan-out's parked iterations). The
  Rust engine decides what it runs on its own parse of the program, before it touches anything, and
  a run it hands back costs no second check. Each run logs one line naming the engine that ran it
  and why (`movement engine: engine=rust|ts run=<id> reason=<reason|admitted>`), at info under
  `rust` and at debug under `ts`, and `GET /api/v1/system/engine-stats` (the `system` scope) answers
  the process's counts since it started: runs not admitted and declined by reason, runs routed and
  run whole, and the evaluator's. Both engines park in one format, so a run parked on one resumes on
  the other. Chunk 6A moved the conformance corpora's runs whole on the Rust engine (v1 and v2) from
  117 and 139 (109 and 126 replayed) in steps: file-level declarations and plugin imports 119 and
  141, extraction and plugin calls 223 and 268 (195 and 234 replayed), folds, `EXISTS`, `IS` and a
  record named twice 289 and 352 (256 and 313); admission walking only what the fired movement
  reaches, 290 and 353 (257 and 314). Before that, 69 and 75 before traversal blocks and the record
  verbs. Each later step is counted in the burn-down entry below. Authors see no difference.
- Under `MOVEMENT_ENGINE=rust`, the Rust engine's admission walks only the movement a run fires and
  the movements it reaches, with the file's declarations and values. A helper movement nothing calls
  no longer sends its whole file to TypeScript. Admission also no longer stops at the first
  construct it does not run: a refusal names every reason it holds, and `GET
  /api/v1/system/engine-stats` gains `runs.allReasons` (runs not admitted, counted under every
  reason each holds) beside `runs.notAdmitted` (counted under the first). Which runs the Rust engine
  takes changes only by the helpers no longer walked: the corpora run one more run each whole on it.
- Under `MOVEMENT_ENGINE=rust`, the Rust engine now runs calls of the movements a program declares
  (as a statement, bound, returned, or as another call's argument; recursion refused before language
  version 3 and bounded by `MOVEMENT_MAX_CALL_DEPTH` from it, which the Rust engine reads once per
  segment where the TypeScript engine reads it per call) and the graphs a run builds: declared edges
  (`companies: <Company>`), writes, matches, position writes and links into a node's edge, block
  heads and expression reads (a field, `COUNT`, `EXISTS`) over one, traversal entries, `lazy`
  entries and `x = lazy …`, and `graph<Shape> { … }`. A source the Rust parser refuses goes on to
  the check, which fails it with its own parse error. Refusals it adds, each before anything is
  asked: `call_park` (an `await sleep` inside a called movement), `cost_cap_inside_call` (a capped
  run that could suspend inside a call) and `lazy_park` (a run that may park holding a lazy walk).
  The corpora now run 394 (v1) and 469 (v2) runs whole on it, the binding × consumer matrix's
  admitted cells included, and 312 and 379 recorded runs replay on it. Authors see no difference.
- Under `MOVEMENT_ENGINE=rust`, the Rust engine now runs records held as values, as the TypeScript
  engine reads them: a walk read as a list of records, a record passed to or returned from a
  closure, fields an object lacks read off `Object.prototype`, records compared by identity, a dict
  made text through its own `toString` or `valueOf`. It also runs `MAP`, `FILTER`, `REDUCE`,
  `GROUPBY`, `KEYBY` and `MEMBERS` whose concurrency is 1, tuple writes, writes and links rooted at
  or spreading any record, and `EXISTS` over a value. The event no longer goes to TypeScript for
  holding such a dict. Mid-run, a record handed to a host request fails the run with
  `MOVENG_UNSUPPORTED` before the request is made. The corpora now run 1006 (v1) and 1309 (v2) runs
  whole on it, and 346 and 429 recorded runs replay on it. Authors see no difference.
- Under `MOVEMENT_ENGINE=rust`, a program that could hand its host a record held as a value — inside
  a plugin's argument, a system write's field, an extraction's `from` text, a reading the Rust
  engine passes to the TypeScript one — now runs on the TypeScript engine from the start
  (`plugin_arg_record`, `write_field_record`, `extract_from_record`, `builtin_arg_record`; likewise
  `at_record_key` and `node_spread_record`), where it used to fail partway. A GROUPBY or KEYBY that
  files a record under the key `__proto__`, and event values shaped like the engine's own records,
  now read as on the TypeScript engine. A collection op's `onError: "warn"` or `"ignore"` no longer
  drops a member the Rust engine could not read; the run fails naming it. Authors see no difference.
- Under `MOVEMENT_ENGINE=rust`, a text holding half of a surrogate pair (a host's JSON can carry one
  as a `\udXXX` escape; a cut through an emoji, `SPLIT(text, "")` or `TEXT.REGEX_EXTRACT` makes one)
  is held and read as on the TypeScript engine. A plugin's, a file reader's or a model's answer
  holding one used to fail the statement, and an extraction reply holding one was asked again; an
  event holding one, `SPLIT(text, "")` of an emoji and a match through one ran on the TypeScript
  engine; a cut through an emoji (a trace's sample, a source file bounded for the prompt) dropped
  the emoji where the TypeScript engine keeps its first half. Authors see no difference.
- Under `MOVEMENT_ENGINE=rust`, the Rust engine reads date text as the TypeScript engine's `Date`
  does: V8's parser, its ISO form and its legacy one (`March 12, 2026 9:30 PM`, `12/03/2026`, `Thu,
  12 Mar 2026 09:30:00 GMT+0530`, two-digit years, zone words, comments in parentheses), NaN where
  V8 gives NaN. `DATE`, `DATETIME`, `DATE.FORMAT`, `DATE.FORMAT_ISO` and a filter's `<`/`>` between
  two texts no longer go back to TypeScript. A date-time with no offset is read in the local zone,
  which is now a run input: the shim hands the engine its process's zone
  (`Intl.DateTimeFormat().resolvedOptions().timeZone`, the zone `Date` reads in), checked against
  `Date`'s own wall clock first — under a `TZ` whose zone `Intl` cannot name as `Date` reads it
  (`GMT+3`, `UTC+3`; a `TZ` `Intl` names no zone for, such as `utc`, is read as `UTC` when `Date`
  agrees) the run and the expression stay on the TypeScript engine (`local_zone_unverified`) — and
  an embedder's run with none reads UTC (`localZone` in
  [`docs/contracts/host-families.md`](docs/contracts/host-families.md); optional, so the contract's
  version is unchanged).
- Under `MOVEMENT_ENGINE=rust`, the Rust engine retirement's burn-down (chunk 7A), as the
  conformance corpora count it. Each step's runs run whole on the Rust engine, all agreeing with
  TypeScript (v1 / v2, and v3 once its corpus arrived), with the recorded runs replayed on it (of
  443 / 542):
  - Task 1, admission walks only what the fired movement reaches and names every reason: 290 / 353
    (257 / 314 replayed).
  - Task 2, calls of declared movements and the graphs a run builds: 394 / 469 (312 / 379).
  - Task 3, records held as values and collection ops: 1,006 / 1,309 (346 / 429). These counts, and
    every count before Task 7's, include programs that only ever failed their check: the run-whole
    definition that excludes them arrived with Task 7.
  - Task 4, awaits, `parallel` and `race`, parks anywhere and every park state resumed: 1,060 /
    1,363 (392 / 475). The forward merge that brought the v3 corpus: 1,060 / 1,362 / 1,918.
  - Task 4b, data never read as an engine object; Task 4c, language version 4's four changed
    constructs; Task 5, the regex dialect, Unicode case mapping, mixed-key sorts and
    `Object.prototype` reply fields mirrored from V8 and zod; Task 5b, V8's date parser and the
    local zone as run input: the same 1,060 / 1,362 / 1,918.
  - Task 6, the rest of the burn-down (the entry above): 1,188 / 1,499 / 2,556.
  - Task 4d, a file is only what an envelope declares: 1,180 / 1,491 / 2,547 (the corpus cases that
    handed the engine a descriptor-shaped dict as a file are triaged).
  - Task 6b, admission reads the checker's types for parameters, calls and spreads: 1,174 / 1,485 /
    2,566, with 6 / 6 / 4 runs counted apart as failing mid-run by name (`MOVENG_UNSUPPORTED`), each
    a corpus case pinning that same failure on both engines. Its fix round's commit subject says
    "text coercions are values", which is not what it did: `MULTI(co)` written into a field
    (`write_field_record`) or handed to a value parameter (`call_arg_record`) stays refused.
  - Task 7, the counts made honest. A Rust-routed program is now checked before its segment opens,
    as the TypeScript route checks it, so a program that fails its check makes no host request on
    either engine and never reaches the Rust engine; such runs used to count as run whole. Of 1,193
    / 1,514 / 2,662 runs attempted, 1,023 / 1,251 / 2,152 run whole; 12 / 21 / 86 are refused at
    admission by name, 6 / 6 / 4 fail by name, 0 / 0 / 3 are declined, and 152 / 236 / 417 fail
    their check before a segment opens. The recorded runs replay 430 / 519, every run the Rust
    engine ran to an ending judged by its verdict. Nothing to set.
- CI's size warning for the API's WebAssembly artifact (`movement.wasm`) moves from 800 KiB to 1 MiB
  gzipped, and its failure line from 1 MiB to 1.5 MiB: it is 963 KiB (986,091 bytes) as chunk 7A
  ends, the readings of records held as values having first taken it past the old line. The
  browser's artifact is unchanged. It now crosses the 1 MiB warning at 1,171,349 bytes, still under
  the failure line: a paused run's closures, walks and local shapes are rebuilt on resume from the
  syntax tree saved with the pause rather than looked up by position, and reading that tree back
  takes about 100 KB. The Rust checker now ships inside it too (a run on the Rust engine is checked
  by it), which takes it to 1,494,633 bytes, still under the failure line.
- The browser now loads the parser's own WebAssembly artifact (`movement_parser.wasm`, 325 KB
  gzipped, a little over the earlier 323 KB because the parser reads text in the engine's in-band
  form, so a U+FDD0 or a lone surrogate half in a source crosses it exactly), not the API's
  (`movement.wasm`, parser and engine, 711 KB gzipped). The API artifact's size warning in CI moves
  from 600 KiB to 800 KiB gzipped (it still fails at 1 MiB): the Rust engine's traversal blocks,
  record verbs and wake-driven executor took it past the old line, and extraction, the next slice,
  adds more.
- A second deployment shape for automations' background work, push-tick (`deploy/SELF_HOSTING.md`,
  "Deployment shapes"). In `AUTOMATIONS_DRAIN_MODE=external`, `AUTOMATIONS_TICK_URLS` and
  `AUTOMATIONS_TICK_KEY` (new, optional, set together or not at all; half the pair fails boot) make
  each enqueue POST a drain tick to every URL, so a door's work starts without waiting for the
  scheduled tick. `node build/scripts/drain_once.js` (new) drains until idle and exits, for a
  scheduled job with no HTTP. Nothing changes for a deployment that sets none of them.
- On every language version, a binding, function or closure whose inferred type has more than
  10,000 distinct parts is refused (`MOV_TYPE_TOO_LARGE`); split the value into named parts or
  declare its shape. Why: a chain of closures, each returning a map of the last one's value, made
  saving an automation take minutes. The checker is now linear in a type's distinct parts, and this
  limit bounds what one program can cost to check. It is a safety limit, not a language rule: no
  program that reaches it ever checked in reasonable time.
- From language version 5, a dotted call of a function that is no built-in (`o.nope()`, `box.g()`) is
  `MOV_FUNCTION_UNKNOWN`. The engine runs `o.f(…)` as `f` in `o`'s scope, and outside a write field
  there was never such a function: the run always failed where it reached the call. Versions 1–4
  are unchanged, as are a built-in in a record's scope (`o.UPPER(name)`) and a write field's own function.
- The engine's unsupported-construct scan reads a movement as the language version it is pinned
  to, so a form version 5 reads differently is scanned as what it means under the pin.
- A closure written in a movement body holds the scope it was written in by reference, as a
  JavaScript closure does (and a file-level closure already did), rather than a copy of it. A wait
  writes each scope once and each closure as its code and the scope's number, so a parked state
  grows by a few hundred bytes per closure: 14 unused closures in one body park at 8 KB, where
  each copied every earlier one and the state doubled per closure (15 MB). Every language version,
  and a run parked before this resumes with its copies as it did. A parked run now sees what an
  unparked run sees: under version 4 and later, a `MAP` member that parks and returns closures
  which write an outer handle, run by `parallel`, ends with the handle all of them wrote (the outer
  read `"v2"`, as unparked), where it split the handle across the park and the outer read a stale
  `"one"`.
- A named function's declared return no longer hides what its body may hand back: under language
  versions 3 and 4, `function f(): <text> { return COALESCE(org, "x") }` is a call whose use in a
  graph entry, a spread, a written field or a plugin argument is refused at the use, as a closure's
  call is (a use that reaches data cannot hold a record, on every version). A call back into a
  function from its own body (declared recursion) carries nothing for that edge, so recursion is
  no call cycle. The declaration itself is refused only from version 5.
- Security: a Mailgun inbound attachment is fetched with the deployment's key only from an https
  storage URL under `MAILGUN_SENDING_DOMAIN` (`/v3/domains/<domain>/…` on a `mailgun.net` host);
  any other Mailgun URL is refused. Inbound-only deployments must now set `MAILGUN_SENDING_DOMAIN`
  to the domain of their route.
- Moving an automation up to language version 4 now warns (`MOV_HANDLE_READ_FOUND`, a move-up
  warning) on a read of a write handle's `url`. Under version 4 it reads the found record's url,
  where versions 1 to 3 read the link the write returned (null when the update returned none).
  The handle's own result-shape fields other than `url` (today only `externalId`) are exempt.
- A field or child node named `__proto__` in a node declaration or an extraction is refused
  (`MOV_SHAPE_FIELD_PROTO`), and so is a binding, parameter or alias named `__proto__`
  (`MOV_NAME_PROTO`), on every language version. Both used to validate but misbehaved at run time,
  because JavaScript reads that key as an object's prototype: the extracted record never held the
  field, a closure's parameter read as `{}`, and a parked binding was dropped so its resume
  failed. A bug fix, not a language version: an automation using one now fails its check; rename
  it.
- A map spread into a graph (`held = { k: r }` then `graph { ...held }`) that holds a record under
  any key, at any depth or in one arm of an operator, is refused where it is written
  (`MOV_GRAPH_SPREAD_RECORD`, with the path), on every language version. It used to validate from
  version 2 and fail the run at the spread. A bug fix, not a language version: write a field off
  the record, or write the record into the graph as an entry of its own (`k: r`). An unshaped
  spread whose keys nothing names (version 1's map literals) is refused as untyped alone; the
  record's refusal comes with the shape it asks for.
- A graph entry that is not one record or a list of them but may hold a record
  (`graph { a: COALESCE(r, "x") }`, an `IF` arm) is refused where it is written
  (`MOV_GRAPH_ENTRY_RECORD`, with the path), on every language version, on the same terms as a
  spread: it used to validate and the run stored the record as a field. `a: r` (an edge holding
  the record) is untouched.
- A call's value holds what any of the function's returns may hold, so a record or file a return
  hands back through `COALESCE`, `IF` or `MULTI` (`f = () => COALESCE(org, "x")`, or returns that
  disagree) is refused where the call's value goes, as the bound conditional is: a graph entry
  (`name: f()`), a spread, a written field, a plugin argument, an extraction input, a `MAP` or
  `REDUCE` over it. A named function's bound call on every version; a closure's call (and any call
  inside an expression) from version 3, where they run. It used to validate, and the engine handed
  its own record object onward. A bug fix, not a language version: return a field off the record.
  A declared return type that does not take what a return may hold (`(): <text> => COALESCE(org,
  "x")`) is `MOV_RETURN_TYPE` at the declaration from **version 5 (Dancing Wren)**: it ran on
  versions 3 and 4 while the call was unused or only compared, so there the declaration is clean
  and the call carries what the body may hold, refused where it reaches data.
- A `parallel` or `race` receipt holds what its arms return, as `[a(), b()]` does, so a record an
  arm hands back (a write handle, a found record) is refused where the receipt or a slot of it
  (`AT(r, 0)`) is written into a field, a graph entry, a plugin argument or an extraction input:
  inline closure arms, named closure arms and named movement arms alike, on every language
  version. It used to validate, and the engine wrote its own handle object into the field
  (`{"kind":"handle",…}`). A bug fix, not a language version: return a field off the record. A
  literal index reads its own slot (`AT(r, 1)` of a text arm is written; `graph { a: AT(r, 0) }` is
  an edge, as over `[a, "x"]`). Arms that return values leave the receipt plain data. A receipt
  whose every slot is a record is an edge list at a graph entry (`graph { a: r }`), as
  `graph { a: [made(), made()] }` is; one that mixes a record with a value stays refused, and the
  message offers the record slot (`a: AT(r, 0)`). A record slot of a parallel/race receipt written
  as a graph entry (`graph { a: AT(r, 0) }`, or `h = AT(r, 0)` then `graph { a: h }`) was stored as
  the engine's own object; it is now an edge to that record (both engines), on every version, as a
  bug fix under the no-record-inside-data rule, not a version change. On version 1, which does not
  type a call's value (the documented B4 gap), a receipt is stricter than the list literal
  `[made(), made()]`: it is refused where the literal is accepted, because accepting it leaks.
  Arms known where they are written are typed too: a name bound to a list of functions
  (`arms = [made, label]`), or to a `MAP` whose closure returns a closure
  (`MAP(xs, (n) => () => made())`), type the receipt by what those return. Arms known only at run
  time (a `FILTER` or concatenation of such lists, a list passed in or returned by a call) stay
  untyped, so a checked program can still hand a record through them.
- A union whose every member is a record (`COALESCE(a, b)` of two records, or a function returning
  one of two) is one record for the graph entry: `a: r` over it is an edge, as it is over one
  record, on every version. It was refused as a field holding a record. A union that mixes a record
  with a value is still refused.
- A closure's or function's returns are flattened and deduplicated, and the kinds of engine object
  a type holds are remembered per type, so a chain or fan of calls checks in linear time.
- A plugin argument the plugin declares a value type for (text, a file, …) takes no record or file
  that type does not hold, on every language version (`MOV_CALL_ARG_TYPE`, with the path): a file
  handed to a text argument (`tag(label: f)`, or one arm of a `COALESCE`), a file or record under a
  key or in a list of the value (`tag(label: { a: f })`, `ocr(doc: { a: f })`). Each used to
  validate, and the plugin was handed the engine's own description of the file or record. A bug
  fix, not a language version: pass the file's text (`READ(f)`), a field of the record, or the
  file itself to an argument that takes a file.
- A run's result (and the run records and views built from it) never carries a write record's
  `old` member (it only exists under language version 4), the engine's own handle for the record as
  found (its instance, adapter slug, credential name and full schema). `-[:@old]->` still reads it
  during the run.
- Redis is optional. The API connects to Redis only when `MESSAGE_QUEUE_REDIS_HOSTNAME` is set
  (the port still defaults to 6379); unset, nothing ever tries to connect, in every environment.
  Without it the runaway-loop guard counts in each API process's memory (exact for one instance;
  several instances each count only their own firings), the icon cache is off, and in-flight MCP
  OAuth state is not shared between instances. The bundled composition and the Render blueprint
  still name their Redis. The `localhost` default the API used outside production moved into the
  dev loop, which exports it for the Redis container it runs.

### Fixed

- A hop's alias read under 5 (`c.name` in `-[c:company WHERE c.name == "Acme"]->`) works over
  records the run already holds: an extraction's entities, nested ones too, a `node { … }` or
  `graph { … }` literal's entries and the records written onto a local node. Before, both engines
  failed the run with "edge-property reads outside a traversal WHERE", so these programs had no
  runnable version 5 spelling. A bare name there is the variable it names, as everywhere under 5.
- A hop's WHERE over an extraction's entities runs in a block head and an expression
  (`deals-[c:company WHERE …]-> { … }`, `Text.join(deals-[c:company WHERE …]->.name, ", ")`), on
  every language version. Before, only `exists` ran it; the others failed the run.
- `MOVEMENT_ENGINE=rust`: a file bound to a name such as `fields`, `body`, `head`, `position`, `op`,
  `mapping`, `closure`, `params`, `origin` or `handle` is a file again after a park and resume
  (before, it came back as a dict and `READ` of it failed). The host now finds a parked state's
  files by the park's structure, never by a member's name, so data shaped like a file (a JSON field,
  an adapter's answer) is never revived as one, whatever key it sits under.
- A graph literal spreading the event (`graph { ...msg }`) or a member of a record (`graph<S> {
  ...co.meta }`, `...msg.meta`) passed its check and then failed every run (MOVENG_UNSUPPORTED for
  the event, MOVENG_RUNTIME for a record's member). The event is now copied as any record is, and a
  record's member reads its field, on both engines.
- `MOVEMENT_ENGINE=rust` runs more automations whole instead of handing them to the TypeScript
  engine: a `match` over a tuple of paths, `IS <Declaration>` of a graph literal holding a system's
  records, a graph spread of the event or of a record's member, `refresh`, and a function (a
  library's too) returning its closure's call. Nothing to set.
- `MOVEMENT_ENGINE=rust` parks and resumes as the TypeScript engine now does: one write handle two
  names hold is written once and comes back as one, a library's node declaration or function is
  found again in its library, and a closure bound at a file's top level is in scope in that file's
  functions and parks by name. A state either engine parks resumes on the other.
- `IS <Declaration>` against a declaration a library writes, of a system's record, failed on
  `MOVEMENT_ENGINE=rust` naming the declaration as unknown; it now compares as on the TypeScript
  engine.
- An extraction's `through` stage naming a priced plugin imported under another name (`import {
  fetch_url as fetch } from plugins`, then `through [fetch(url: …)]`) escaped the run's cost cap:
  the engine looked the plugin up by the name the stage wrote, found no plugin of that name, and
  invoked it as unpriced, under that name. It is now looked up and invoked by the name it is
  registered under, so a run that has spent its cap stops before the plugin starts, and the plugin
  is fed the arguments it declares (its required and extraction-fed ones). A plain call (`page =
  fetch(url: …)`) was already priced by its registered name.
- A run parking on an await could miss a wake that arrived while it parked, and then wait forever.
  The park now writes the parked run before the correlation that points at it, so a wake in between
  finds both or neither. When the re-check after parking itself fails (the remote is down), the run
  stays parked without a wake and the failure is logged with the await's key; the adapter's own wake
  covers later landings.
- Engine: the interpretability scan honours the run's language pin. The save-time check of which
  constructs the engine can run now reads an automation under its pinned language version, not the
  current one, so it reports for a version 1 or 2 automation what the engine would refuse under that
  version. For example, a call to a function written in another letter case reaches the function
  only from version 3: under version 1 or 2 the check now reports it as an unsupported function
  call. The demand scan (which systems' schemas a run's check is given) also reads an automation
  under its pin, including a version 1 or 2 collection operation (`MAP`, `FILTER`, `REDUCE`, …),
  which demands what it read before.
- For embedders: the Rust engine's `eval_expression` refuses an envelope with no `languageVersion`,
  naming it. It used to read a missing version as the oldest behaviour. Pass the movement's pin.
- For embedders: `trace.append` now requires `wire: true`, with its entries on the eval wire. The
  Rust engine now also asks `ids.mint`, `llm.client.call`, `llm.transforms.invoke`,
  `files.resolveFileText` and `log.write`.
- `write v { … }`, where `v` is an `IF` or a `COALESCE` of two records with no one type, no longer
  reports the checker's own internal error (`MOV_INTERNAL_UNTYPED_BINDING`) on any language version.
  `v` is read as what it may hold, as `delete` and a graph entry read it: records alone are one
  record; one that may be absent, or a value among them, is `MOV_WRITE_POSITION_NOT_RECORD`.
  A write in place to one of several records (`write who { … }`) is held to every member on every
  version, so a field one member lacks is `MOV_WRITE_UNKNOWN_FIELD` and every write check applies to
  each.
- A run that names a credential for a remote adapter (`x(credentials: X)`) now fails when it is not
  the credential the adapter was installed with, saying the remote install serves only its own. It
  used to be ignored: two accounts on one remote adapter silently reached the install's account, so
  writes landed in the wrong workspace. Naming the install's own credential, or none, is unchanged.
  Per-run credentials for remote adapters are still to come.
- A `parallel` or `race` arm that names a closure written in the movement body (`f = () => { … }`
  then `parallel([f, g])` or `race([f, g])`) and waits inside it resumes. It used to fail "resume:
  no body for arm 0", because the resume looked an arm's name up only as a movement. It now finds
  the closure by its name in the scope around the combinator, as the run did, and its arm resumes
  with the scope it brought in. Every language version; a parked state is unchanged. `MOVEMENT_ENGINE=rust` resumes it the same way, and a scope cycle
  (a closure whose scope reaches back to itself) settles there as on the TypeScript engine.
- A movement that holds a written record (or a built node) and then waits inside a function it
  calls resumes again. Since the previous fix below, resuming it failed "the parked state refers to
  write handle(s) #0 that it never wrote", because the resume read the movement's own names from
  a copy that only pointed at the record. The resume now finds each record wherever the parked
  state wrote it. Every language version; a parked state written before is unchanged and resumes.
  `MOVEMENT_ENGINE=rust` resumes it the same way, and also resumes one whose name matches a part of
  the parked state's own layout (a record named `body`, `position` or `fields`, say).
- `MOVEMENT_ENGINE=rust` reads a `parallel` / `race` receipt's record slot as the TypeScript engine
  does (the record from language version 5, null before), and runs whole a value that may be a
  record or a value handed to a record parameter under versions 1 to 4 (`position_arg_record` no
  longer appears for it), ending as the TypeScript engine does.
- Two names for one written record stay one across a wait (`b = a`, `b = write a { … }`, or a
  closure that captured it). After resuming, an in-place `write a { … }` or `refresh a` used to
  leave `b` reading the record as it was before the wait; it now reads what `a` does, as a run that
  never waits always did. Every language version: a wait is not part of the language, so what a
  name reads must not depend on it. The same holds for the names a `parallel` / `race` arm or a
  fan-out iteration leaves when it finishes after a wait, and for a node held under two names
  there. A parked state that holds each record once is unchanged.
- A library's closure that waited before testing `x IS <Decl>` against the library's own
  declaration now resumes. The resume looked the declaration up in the root program, so it failed
  "cannot re-resolve code ref", or used the root's declaration of the same name. A parked node
  declaration or function now says which library it belongs to, and is found again there. Every
  language version: the run before the wait already read the library's, so nothing else changes.
  A run that was already waiting when this shipped resumes as before, since its parked state
  does not say which library: one whose library declaration is shadowed by a same-named
  declaration in the root program still reads the root's.
- A closure bound at a file's top level (`f = (n: <number>) => …`), in a library or the root
  program, is now in scope inside that file's functions. The run used to fail "'f' is not in
  scope". It holds its file's scope by reference, as a JavaScript closure holds its module's, so
  it also sees the file's later closures (`f = (n) => g(n) + 1` before `g = …`), and a wait
  stores it by name, so a parked state stays small however many a file declares. Every language
  version from 3, where a closure became callable; it always failed before, so nothing that ran
  changes.
- A record passed to a function another file exports is no longer refused when that file constructs
  the same system ("expects inbox.message, but this argument is inbox.message"). A system is its
  address (the adapter, the credential and the values of literal construction arguments), not
  the name a file binds it to, so two names, in one file or two, for the same system hold the
  same records; a different credential or literal is still a different system, and the refusal
  says which differs. A construction with an argument that is not a literal (`base: b`) stays a
  system of its own. Every language version.
- A Redis outage no longer stalls automations. The loop guard is meant to step aside when Redis is
  unreachable, but a dead Redis used to hang every trigger dispatch indefinitely. Connecting to
  Redis now gives up within seconds, and the guard lets runs through unchecked, pausing its
  counting for five seconds at a time until Redis is back.
- A file whose extracted text contains NUL characters (a PDF with glyphs its font map has no name
  for) no longer fails the run. The text is stored with each NUL replaced by a space, and a failure
  to store the extracted text as provenance is logged rather than failing the run.

### Security

- The Rust engine never takes data an automation reads (a webhook body, an adapter's answer, an
  answer to a question, a callback's fired values, a plugin's output) for one of the engine's own
  objects, whatever keys it carries. Before, a dict whose `kind` named an engine object (`lazyWalk`,
  `closure`, `instance`, `toString`, …) was read as that object, so a webhook body could make the
  run walk a system, or run expression text the body carried. Now such a dict is a plain dict on the
  Rust engine: its `kind` reads as text and a hop off it is refused as a hop off any value is. The
  TypeScript engine has the same fix (the entry below), so a run the Rust engine refuses at
  admission and hands to the TypeScript engine reads such data as data too. Not a language version:
  no construct's meaning changes, and a saved automation runs as it did unless its data impersonated
  an engine object.

- A file is read only where the envelope carrying it declares one, on both engines. Before, any
  value spelling a file's descriptor (`{ "__brand": "FileRef", "source": { … } }`) — a webhook
  body's field, a field answer, a knowledge-graph property, a remote adapter's answer anywhere in it
  — was taken for a live file: `READ`, `extract from [ … ]`, a plugin's fetched record and a write's
  file field read the bytes it named, which could be another team's stored document or any
  connection's file. Now the engine makes a file only at a field a system's schema types `file`, a
  resource's `fileRef`, a field a plugin's output declares a file, `FILE()`'s answer, and a parked
  file the park says is one. The same shape anywhere else is plain data: its keys read and print
  (`TEXT.SERIALISE`), an extraction reads it as its JSON text, `READ` refuses it. No automation
  changes, and there is no new language version.
  - A remote adapter's file is read only at a field its `describe` declares `kind: "file"` (or a
    resource's `fileRef`); the conformance CLI's new `files-declared` check names a field that
    answers one undeclared. File refs sent to a remote adapter (a write, a position's resources and
    evidence) no longer name Listen-Fire's credential or construction args.
  - A callback's `file` parameter is the calling system's handle, and stays data.
  - A run parked before this release that held a file in a value or a record's field resumes holding
    its descriptor as data (`READ` of it fails, naming it); a resource's file still revives as a
    file.
- Every file's bytes are read only for the team the run belongs to. A stored document is read only
  when it is the team's (`FILE()` artifacts and a manual run's uploaded files are now stored under a
  per-team key prefix; a plugin's stored document is the team's by its document row); the store
  reads a key only from a URI of its own bucket with no empty, `.` or `..` segment. A connected
  system's file is read only through the instance the run itself holds for that system, never one
  the file names. A file whose handle is a URL (email, WhatsApp) is fetched only from where its
  system's configuration says it issued it: the email provider's own storage; WhatsApp's configured
  Twilio account's media (none when `TWILIO_ACCOUNT_SID` is unset) or a URL this deployment exposed.
  A file written into text — a field, a prompt, a trace — is only its name, type, size and handle;
  its source, credential and URL are never written, and reading them off a file gives nothing.
  Anything else fails the run with `FileOutsideTeamError` (`FILE_OUTSIDE_TEAM`), never an empty
  read, and nothing is fetched. Operators: a `FILE()` artifact or a manual run's file stored before
  this release, still held by a parked run, is no longer readable by it.

### Changes to what a saved automation does (every language version)

- A field or child node named `__proto__`, in a node declaration or an extraction, is refused
  (`MOV_SHAPE_FIELD_PROTO`). It used to validate, but the extracted record never held the field:
  JavaScript set the record's prototype from the model's answer instead. A bug fix, not a language
  version: an automation declaring one now fails its check on every version; rename the field.
- A binding, a parameter or an alias named `__proto__` is refused (`MOV_NAME_PROTO`). The engine
  keeps a scope's names as an object's keys, and JavaScript reads that key as the object's
  prototype: a closure's parameter so named read as `{}`, and a parked binding so named was dropped,
  failing its resume. A bug fix, not a language version: rename it.
- A record plugin's answer whose data holds an own `__proto__` key (as JSON text makes one) keeps it
  as a key on both engines. Before, the TypeScript engine lost it: preparing the answer assigned
  each key, which made it the answer's prototype. Merging the data into the record still assigns, as
  JavaScript's `Object.assign` does, so the key becomes the record's prototype and a field read goes
  through it.
- A prototype a record plugin's data gives its record does not survive a park, on either engine: the
  parked record holds its own fields only.

### ev1-protocol

- Adapter protocol 2 gains module declarations, without a version bump: a manifest may declare
  `credentials` (`static` or `oauth2`, with its authorize and token URLs), `inbound` (the door's
  provider key, a signature scheme and the headers carrying it), `poll` and `periodic`. A request
  may carry the install's resolved `credential`, and a response (success or failure) a
  `credentialUpdate`. Three optional methods: `poll`, `refreshCredential` and `runPeriodic`. A
  declaration without its method, or a method without its declaration, refuses the manifest. An
  older server declares none of it and is unchanged; nothing in the host acts on it yet.

### ev1-public

- Contributors: the engine package now has public entries under `packages/movement-engine/public/` (the engine, host, run host, adapter, catalog, inbound, models, files, log, testing), and `code:type-check` in apps/api runs an engine boundary guard that fails if the API imports more engine internals than the recorded baseline. No change to a deployment.

### ev1-golden

- A golden corpus now records how every inbound door answers today (webhook-sync per provider, the
  remote adapter push doors, the shared Telegram bot, both Slack app doors, WhatsApp, Resend mail,
  `/api/cb`, `/api/asks`, the valuations webhook routes), with the callback URL of every provider key
  and every mount path. No behaviour changes; it is the baseline the shared inbound core must match.

### ev1-judge

- The entity identity judge (which candidate record is the one being written) moved into the engine package with its prompts as files; the hosted platform wires it to its model and Jev clients and decides exactly as before (replayed against recorded cases).

### ev1-filetext

- Reading a file's text (PDF text layer then OCR, decks, spreadsheets, CSV, audio) moved into its own
  package, `packages/file-text`. OCR, transcription, the spreadsheet model call, the byte source and
  the logger are passed in, so a shell without the hosted product can read files. The text read from
  the same files is unchanged.

### ev1-providers

- The model providers (OpenAI, Gemini, Claude on Vertex, Anthropic) and the embedding, image and
  transcription callers moved into a new `model-providers` package. Vendor SDKs load on first use,
  and the package reads no process environment; the hosted API passes its own. No behaviour change.

### ev1-pricing

- Model prices are data: `packages/movement-engine/lib/models/prices.json`, read through `pricing.ts`. The hosted product's costs are unchanged to the microdollar.
- `lf` now prices its model calls from the same table and charges them to the run, so a run's cost cap sees them.
- The extraction output budget is a host input (`outputBudget`) rather than an environment read inside the engine; the hosted product still reads `EXTRACTION_OUTPUT_BUDGET`.

### ev1-callbacks

- `lf` takes callbacks: a run's `callback(…)` is called at `lf serve`'s `POST /api/cb/<id>` (its
  `url`) or with `lf call <id> --body <values.json>`. The values are checked against the callback's
  parameters; the body runs once, then the run's `await cb-[:Called]->` resumes. A callback closes
  when its run ends, however it ends.
- `lf.yaml` takes `publicUrl`: where this lf is reached from outside. A callback's `url` is under it
  (else under where `lf serve` listens).
- `lf cancel <run> [--reason <text>]`: a parked run is settled failed with the reason, its
  callbacks closed. A run another lf process is stepping stops at its next statement.
- The hosted product's callbacks are unchanged (same table, ids, links and answers); their store now
  serves the run host core's callback family, which lf's SQLite store serves too.

### ev1-lfhost

- `lf-host`, a new Rust binary (`crates/lf-host`), is the first slice of the one-binary `lf`. It reads
  the same project (`lf.yaml`, the externals, the secrets) and `lf-host check` prints exactly what
  `lf check` prints: it starts the externals, builds the same catalog byte for byte, and runs the Rust
  checker natively. Nothing else of `lf` is in it yet; the TypeScript `lf` is unchanged and still
  the one to use.
- The run host's state can now live in a Rust SQLite store with the TypeScript lf's schema. The run
  host's contract suite drives it over a stdio JSON-RPC bridge (`lf-host --contract-store`) and it
  passes every case (30 of 30).
- `lf check` reports a file that does not parse at the column the parser names. It reported column 1
  for every such file.

### ev2-cbhost

- The hosted product now runs a fired callback's body with the same body runner lf uses (the run
  host's core). Webhook URLs, callback ids, door answers, database rows and the `fire_callback`
  work kind are unchanged, so callbacks already queued still run.

### ev2-plugins

- The bundled plugins' specs are data in the engine package (`movement-engine/public/plugins`): each
  one's parameters, declared output and effects, and whether it is priced. The hosted catalog reads
  them from there; the product keeps only each plugin's implementation and its catalogue page text.
  What the checkers see is unchanged (held against a recording taken before the move).

### ev2-secrets

- One secrets family for every host: resolve a credential, write it back at the version it was read
  at (a write against a newer version is refused), and refresh it at most once at a time, across
  processes too. The host refreshes an `oauth2` credential itself with the standard refresh-token
  grant at the token URL the module declares.
- The platform's connected credentials: the Dropbox refresh, and the Google and Gmail token
  rotations, now write back through it. Two workers that find the same expired Dropbox token now
  make one token call; before, both refreshed. The stored encryption and each payload's shape are
  unchanged, so existing connections read and write as before.
- `lf`: a refreshed token is written back under a lock file beside the secrets file, so `lf serve`
  and an `lf run` beside it spend a refresh token once. A credential from the environment is still
  used for the run only, with one warning.
- Adapter protocol 2, within version 2: a module whose manifest declares a credential is sent the
  install's credential on every call (only the fields it declares, only over HTTPS or loopback),
  and its `credentialUpdate` is written back, from a failed call too. An update naming a field the
  module does not declare is refused. In `lf` today; hosted installs do not store declarations yet.

### ev2-inbound

- Every inbound webhook now goes through one shared inbound core in the engine package (signature
  schemes, the capture-queue-ack pipeline, the emit and wake push doors, and an HTTP contract suite),
  so `lf` can serve the same doors next. Webhook URLs, signature headers and keys are unchanged for
  every provider.
- Fixed: a built-in provider's delivery is no longer refused 401 because an `x-listen-fire-signature`
  header beside its own good signature was wrong. That header now verifies remote installs only.
- Fixed: a webhook delivery whose receipt could not be queued was acked 200 and the receipt never
  ran. It now answers 500, so the provider retries and the stored receipt is queued again.
- Fixed: a webhook body over 100 KB is answered 413 with `{"error":"payload_too_large"}`, the doors'
  JSON error shape, instead of an HTML page.

### ev2-lfengine

- `lf-host run --event <file> [--dry-run]`, `lf-host resume [<run>]` and `lf-host runs` run movements.
  The Rust engine is linked into the binary and driven natively, not through WASM. A sleep or an await
  parks into the same SQLite state file the TypeScript `lf` writes, and either binary resumes it.
- Externals are processes reached over adapter protocol 2. Every answer is held to the protocol's
  schemas, files cross as URLs, and the per-run call ceiling and dry-run capture behave as in `lf`.
- On the example project, its fixtures and the reference fake CRM, both binaries print the same lines
  and leave the same state file and the same writes in the external.
- Not in `lf-host` yet: `serve` and the inbound doors, callbacks, `cancel`, model calls, credential
  refresh, and `run --webhook`. The TypeScript `lf` is unchanged and still has them all.

### ev3-oauthfake

- The dev loop has a fake OAuth2 provider in fake-channels (`/oauth`): authorize, token for the authorization_code and refresh_token grants with rotating refresh tokens, a protected endpoint, and injectable expiry and failures.
- With `MOCK_OUTPUT_ADAPTERS=true` the Dropbox auth client signs in and refreshes against it, and the fake Dropbox refuses access tokens the provider has expired.
- `pnpm dev:oauth setup`, `pnpm dev:inject oauth-expire|oauth-config` and `pnpm dev:inspect oauth` drive and read it; documented in `docs/dev-loop.md`.

### ev3-otherdoors

- The mail doors (Resend, Mailgun inbound, Mailgun events) and the shared Slack app and Telegram bot doors now run on the inbound core. Every path, header and signature is unchanged; the golden corpus gained 21 Mailgun cases and passes unchanged except the fixes below.
- Fixed: emit and wake bodies over 1 MB answer `{"error":"payload_too_large"}` with 413, like the webhook door (they answered express's HTML page).
- Fixed: a Mailgun event whose signature is the wrong length, or missing, answers 406 (it answered a 500 that Mailgun would retry).

### ev3-connect

- `lf connect <credential>` connects an OAuth credential the way its external's manifest declares
  it. lf prints the provider's sign-in URL and opens it, takes the redirect on a loopback port
  (`--redirect-port N` for a provider that wants an exact redirect URI, `--no-browser` to only
  print the URL), exchanges the code, and writes the tokens into the secrets file. The secrets
  entry must already name its external and your app's `client_id` (and `client_secret`); those
  and every other field are kept.
- One connect flow in the engine package, driven by the declaration (authorize and token URLs,
  scopes, where the client authenticates, PKCE, extra authorize parameters). The platform's
  Attio, Airtable, Dropbox, Google and Gmail sign-ins now run on it. Their callback URLs, the
  parameters of each authorize URL and code exchange, the 15 minute single-use state, and the
  stored credential shapes are unchanged, so existing connections and registered redirect URIs
  keep working. Slack keeps its own installer flow.

### ev3-lfdoors

- `lf serve` takes deliveries at `/api/public/webhook-sync/<provider>/<install>`, the same door the hosted
  product serves, on the shared inbound core. `/hooks/<external>/<install>` keeps working as lf's older
  name for it and still answers `202 { runs }` with the runs it started. The webhook-sync door queues
  events and answers `{ ok, eventsProcessed }`.
- An external that declares `inbound` in its manifest has its deliveries verified by the declared scheme.
  The secret is the install's `webhook_secret` field, or the field `webhook.secretField` in
  `lf-external.yaml` names. An external with only the `webhook:` block verifies as before.
- A signed delivery with a missing, empty or placeholder secret is refused, whatever the scheme.
- The push doors (`emit`, `wake`) and `lf run --webhook` run on the same core. A pull cursor an external
  returns from `preprocessInbound` is now kept in lf's state and handed back on the next delivery.
- A delivery with an unreadable body now answers 500 (it was 400), and a refusal now carries a code
  (`signature_invalid`, `unknown_provider`, `subscription_not_found`) in place of a sentence.

### ev3-kit

- A built-in integration can now be a module: written once with the module kit
  (`packages/module-kit`, `defineModule`), loaded in process by the platform and served as a
  protocol-2 process by `serve-module` everywhere else. A module reaches no part of the hosted
  product, no database and no recording layer; a check in each module's type-check holds that.
- Dealroom is the first: `@lf/dealroom` (`modules/dealroom`). Nothing changes for a team using it:
  the same requests, the same answers and the same polled events, held by a recording of the old
  adapter replayed against the module both ways. Switching back is one line (`BUILTIN_MODULES`).
- Plugins are modules too. A plugin module declares its plugins as one package, imported by tag
  (``import { `@lf/web` as web } from plugins``) and called through the protocol's new
  `invokePlugin`. The six bundled plugins are still the platform's own for now.
- `lf`: an `lf-external.yaml` may name a `module` instead of a command or a URL, and a plugin
  external is now served (its plugins checked and called). `lf-host` does the same, except a module
  that needs a declared credential, which it checks but cannot run yet.
- Adapter protocol 2 (no version bump): a manifest may declare `plugins`, paired with
  `invokePlugin`; the install manifest file keeps a module's declarations. When a module declares a
  signed inbound, the host refuses a delivery with a missing, blank or placeholder key, or a bad
  signature, whatever the scheme. Built-in doors keep their current behaviour until they move.

### ev4-lfcreds

- lf's secrets file is no longer edited by hand. `lf connect <module>` sets a module up once: it
  installs it if needed (a module package the project has, or a separately-run module at its
  server URL), then asks for its install's secrets — the server secret, the webhook secret
  (generated on enter), and your OAuth app's client id and secret with the loopback port it
  registered — and prints the redirect URIs to register. It never asks for a user's credential.
  `lf connect` with no module lists the modules it knows and whether each is set up.
- `lf credential add --module <module> [name]` creates a named user credential bound to that
  module and the credential its manifest declares (`--credential <declared>` when it declares
  several): it signs in at the provider for an OAuth 2 one, through a loopback redirect (default),
  `--headless` (print the sign-in URL, paste back the URL the browser was sent to), or `--public`
  (through `lf serve` at lf.yaml's `publicUrl`, at `/oauth/callback`); a static one's fields are
  asked for. `lf credential update <name>` signs in again (`--no-reauthorize` to only edit
  fields), `lf credential delete <name>`, `lf credential list` (never a value). The OAuth app
  stays with the install and is not copied into a user's credential.
- Each entry records what it is for: `module:` alone is a module's install, `module:` +
  `credential:` a user credential. An entry written by hand (`external:`) reads as before; `lf
  credential update` records its binding and keeps every field and its name, so webhook URLs
  naming it keep working. Writes go through the secrets file's lock, plain or SOPS (`sops set` /
  `sops unset`, never decrypted onto disk); a credential with fields from the environment is
  refused, since lf cannot write the environment.
- `lf connect <credential>` (wave 3) is replaced by `lf credential update <credential>`.

### lfr-secrets

- The Rust `lf-host` refreshes credentials. Before, it refused a call whose OAuth token was about
  to expire. Now it refreshes the token, as the TypeScript `lf` does:
  - when the token expires within 30 s, and once more when a call answers `unauthorized`;
  - from a module's declared `oauth2` credential (the standard grant at the declared token URL), or
    by the module's own `refreshCredential`, or by lf's `refresh_token` + `token_url` convention;
  - written back to where the fields came from: the plain secrets file in place (comments and order
    kept), a SOPS file through `sops set`, and for the environment, this run only, with one warning.
- One refresh at a time per credential. Within a process the callers share one refresh. Across
  processes they take the lock file beside the secrets file, the same lock the TypeScript `lf`
  takes, so the two binaries never spend one refresh token twice.
- `lf-host` sends a module the credential its manifest declares, on every call. Only the declared
  fields go, and only over HTTPS or to a loopback address. A `credentialUpdate` the module answers
  is written back, from a failed answer too.
- `lf-host connect [<module>]` and `lf-host credential add|update|delete|list` match the TypeScript
  `lf` commands, file format and output. Sign-in works by loopback, `--headless`, or `--public`.
  `--public` finishes through `lf serve`'s `GET /oauth/callback`; lf-host provides the handler, and
  its `serve` mounts it.
- `lf-host completion <bash|zsh|fish>` prints a tab-completion script. It completes the subcommands
  and their flags, the installed and known module names, and the credential names.

### lfr-serve

- `lf-host serve` serves what `lf serve` does: a provider's webhook deliveries (and the older
  `/hooks/<external>/<install>` address), an external's emit and wake pushes, callback calls at
  `/api/cb/<id>`, and due work drained every second. Deliveries are verified by the same seven
  signature schemes and the same signed-inbound rule, with the same 100 KB and 1 MB limits.
- `lf-host` runs callbacks: a run mints them, `lf-host call <id> --body <file>` or the door calls
  them, and the body runs once under the run's lease. `lf-host cancel <run> [--reason]` cancels a
  run, and `lf-host run --webhook` takes one delivery. Either binary can resume what the other
  left, callbacks included.
- `lf-host` reads lf.yaml's `publicUrl`; a callback's link is under it.

### lfr-store

- `lf-host` keeps run state in Postgres when `--store postgres://…` (or lf.yaml's `store:`) says so.
  It uses the hosted product's own tables (`automations.trigger_run`, `parked_run`, `work`, …), so
  the database needs the hosted schema applied; lf-host refuses a database without those tables.
  The default stays the SQLite file `.lf/state.db`.
- `lf-host drain [--until-idle] [--max-seconds N]` is a worker over the work queue: it claims due
  rows one at a time, runs them and exits when nothing is due or the time is up. Any number of
  workers can drain one Postgres store at once, and every run's work is done once.
- A Postgres store's rows belong to one team (`--team <uuid>`, else a fixed uuid for lf). A worker
  claims only its team's work.

### lfr-merge

- The five lf-host streams (upgrade, model calls, Postgres store, secrets and credential commands,
  serve) are one binary. Callbacks and cancel requests are store methods, served by the SQLite file
  and by Postgres alike, so `lf-host serve`, `call` and `cancel` take `--store` too.
- A module external no longer needs `LF_SERVE_MODULE`: lf-host finds module-kit's `serve-module`
  in the project's node_modules, then in the workspace it was built in, and names the fix when it
  finds none. lf.yaml's `startTimeout` (seconds, default 30; or `--start-timeout`) is how long a
  started external has to print its listening line.
- The Postgres store connects over TLS (rustls), verifying the server by default; `sslmode`
  keeps its libpq meaning (`disable`, `prefer`, `require`, `verify-ca`, `verify-full`) and
  `sslrootcert` names a CA file. lf.yaml's `store:` may read the URL from the environment
  (`store: { env: LF_STORE_URL }`) or a secrets entry's `url` field (`store: { credential: db }`);
  a URL with its password written in lf.yaml is refused.
- On Postgres, a run's trace is kept where the hosted product keeps it (a movement step per
  segment on `trigger_run.steps`, at `diagnostics.trace`), so a run another worker resumed shows
  its whole trace.
- `maxRunCostUsd` in lf.yaml caps what one run may spend, as the platform's
  `MOVEMENT_MAX_RUN_COST_USD` does: a run that meets it pauses before the priced call that would go
  over it, and `lf resume <run>` carries on with its usage reset. A callback body, which cannot
  pause, fails at the cap instead.
- An inbound pull cursor (a notify-then-pull source's) is kept only by the SQLite store; a
  Postgres store refuses it, because the hosted product keeps it on a webhook subscription row lf
  has no counterpart for.
### ev4-cleanup

- Dev loop: `pnpm dev:oauth setup` signs an existing Dropbox credential in again when the fake
  OAuth provider no longer knows its refresh token (a fresh checkout, a reset), so the first
  refresh after setup succeeds. An injected WhatsApp document is now a PDF with a text layer, and
  `pnpm dev:whatsapp setup` also provisions `wa_document_intake`, which extracts from it.
- `pnpm checks:corpus`: the reader pass over the still incomplete corpus no longer prints an
  upgrade-rate failure (the floor is checked on the final pass), and the pinned test-only language
  version 99 is accepted rather than warned about.
### ev4-small

- Granola and Evertrace are now modules, `@lf/granola` and `@lf/evertrace` (`modules/granola`,
  `modules/evertrace`), loaded in process by the platform and served by `serve-module` everywhere
  else. Nothing changes for a team using either: the same requests, the same answers, the same
  writes and the same polled events, held by a recording of each old adapter replayed against the
  module both ways. Switching either back is one line (`BUILTIN_MODULES`).
- Both are polled sources with no inbound (no webhook, so no signed-inbound rule applies). Their
  poll is now the module's declared poll: five minutes, the same default as before, and the
  `pollIntervalSeconds` listen option still overrides it.
### ev4-dropbox

- Dropbox is a module: `@lf/dropbox` (`modules/dropbox`). Nothing changes for a team using it: the
  same requests and answers, held by a recording of the old
  adapter replayed against the module in process and served as a process over protocol 2.
  Switching back is one line (`BUILTIN_MODULES`).
- Dropbox's OAuth credential is declared by the module. The platform, as its host, refreshes a token
  about to expire through the secrets family against its own Dropbox app (so a refresh still runs
  once at a time across processes) and hands the module a working token. The dev loop's fake still
  stands in for Dropbox through the module's base URL override.
- Files cross as handles. A Dropbox file read is a handle (its path) that the host redeems through
  `resolveFileRef`; bytes a write carries are read through the host (`ctx.files`). The platform now
  provides `ctx.files` (a team's own bytes). A served module hosts the bytes of a file it returns at
  a short-lived one-use URL and reads a file value's bytes from the URL the host sent; a file it
  returns names its owner type and handle in the wire's spelling.
### ev4-google

- Google Sheets is a module: `@lf/google-sheets` (`modules/google-sheets`). Nothing changes for a
  team using it: the same requests, the same answers and the same writes (create, grant and share a
  spreadsheet, table rows and unique-by overwrites, tab appends, named cells, cells), held by a
  recording of the old adapter replayed against the module in process and as a process. Switching
  back is one line (`BUILTIN_MODULES`).
- The platform now refreshes a module's Google token itself, five minutes before it expires (as
  google-auth-library did), once per credential however many calls find it stale, and stores it
  back in the shape the connect flow wrote. Stored credentials are unchanged.
- The spreadsheets a user granted are the module's own state (`ctx.kv`); on the platform that is the
  same grants table the picker writes, so existing grants carry over untouched.
- `serve-module` keeps a module's state in files when given `MODULE_STATE_DIR` (one file per team),
  and serves one install's construction arguments from `MODULE_CONSTRUCTION_ARGS` (the protocol
  carries none).
- Google Drive is a module: `@lf/google-drive` (`modules/google-drive`). Nothing changes for a team
  using it: the same requests, answers and writes (granted folders and files, a folder's children,
  a file's fields and bytes, folder creates, Google Doc imports and uploads), held by a recording of
  the old adapter replayed against the module in process and as a process. Switching back is one
  line (`BUILTIN_MODULES`).
- A module can now read files out and be handed files in. A file it reads names itself by its own
  handle and the host names it as the install's, so a run can fetch its bytes later; a file handed
  to a write is read at its URL, or else from the platform's files.
- `serve-module` serves a file's bytes at a one-time URL of its own when the module resolves them
  from its provider (set `MODULE_PUBLIC_URL` when callers reach it through a proxy).
- The platform's own Drive calls (the older pipeline outputs) now get their token per call from the
  platform's Google client, and send through Node's fetch instead of node-fetch.
- Gmail is a module: `@lf/gmail` (`modules/gmail`). Nothing changes for a team using it: the same
  requests, answers and sends (the mailbox search, a message's fields, its attachments and their
  bytes, sends and replies with files, and the poll for arriving mail with its checkpoint), held by
  a recording of the old adapter, for a signed-in mailbox and a delegated one, replayed against the
  module in process and as a process. Switching back is one line (`BUILTIN_MODULES`).
- Gmail's credential reaches the module as one set of fields whichever way the mailbox was
  connected. A signed-in mailbox is refreshed by the platform five minutes before expiry and stored
  back as before; a delegated mailbox's tokens are minted per scope by the deployment's service
  account, held in memory until they near expiry (previously minted per call) and never stored.
  The mailbox allowlist is checked before the module is handed anything.
- In the dev loop a delegated Gmail mailbox now authenticates to the fake with a placeholder bearer
  token instead of an API key parameter.
### ev4-plugins

- The six bundled plugins are one module, `@lf/web` (`modules/web`). Nothing changes for a team
  using them: the same model calls, searches, scrapes and stored documents, in the same order, and
  the same answers, held by a recording of the old plugins replayed against the module in process
  and as a process. Switching one plugin back is one line (`BUILTIN_MODULES`).
- A movement may import them as the package, as well as one by one:
  ``import { `@lf/web` as web } from plugins``, then `web.fetchUrl(u)`. Existing imports are
  unchanged.
- `lf`: `@lf/web` runs as any plugin external does (`module:` naming `modules/web`). Off the
  platform it reads models through Anthropic and the web through Bright Data, on a `web` credential
  whose fields are all optional; with no scrape provider it reads a page with a plain request. It
  has no profile reader, gated-document browser or document store there, so a LinkedIn address or
  a gated deck fails, naming what is not available off the platform (the research plugins log that
  failure and read on, as for any page that fails).
- `examples/lf-custom-plugin`: a plugin module of your own, in one file with no imports, dropped
  into a project's externals.
### ev4-crm

- **Behaviour change (action may be needed): Affinity, Airtable and Attio webhooks are now refused
  when their subscription has no signing secret.** The three now run as modules that declare a
  signed inbound, and the host refuses a delivery whose secret is missing, blank or `pending`, or
  whose signature is wrong (Henry's 2026-10-17 rule, one rule for every scheme). Before, Affinity
  accepted every delivery when no Webhook Signature Key was set, and Attio and Airtable verified
  against an empty secret. Affinity listeners need the account's Webhook Signature Key on the
  credential, then the listen re-registered. The API logs at boot how many live subscriptions this
  refuses, per module (a count only).
- Affinity, Airtable and Attio are modules: `@lf/affinity`, `@lf/airtable`, `@lf/attio`
  (`modules/<name>`), each on its module line in `BUILTIN_MODULES`. Webhook URLs, valid signatures,
  stored credentials and the connect flows are unchanged. A recording of each old adapter against
  fake-channels replays identically against the module in process and over protocol 2 (Airtable
  over protocol 2 without its `base:` argument, which the protocol does not carry). Switching back
  is one line per module.
- The module kit lends a module the host's models (`ctx.models`: Affinity's fuzzy matches and
  location formatting) and a fetchable URL for a held file (`ctx.files.expose`: Airtable
  attachments); each is refused by name where a host lends none (the `serve-module` command line
  lends no models). A module's credential may carry `refresh`, the host refreshing it with its own
  OAuth app (the platform does so for Airtable when a token is refused).
- Airtable and Attio declare an OAuth 2 credential in the protocol's token fields; the platform
  reads and writes its existing rows in their stored field names. Airtable's webhook refresh worker
  now reaches Airtable through the registry, so it follows the line.
### ev4-chat

- Telegram is a module: `@lf/telegram` (`modules/telegram`). Nothing changes for a team using it,
  whether it brings its own bot or connected the platform's shared bot: the same Bot API requests
  and the same answers, held by a recording of the old adapter replayed against the module in
  process and as a process. Switching back is one line (`BUILTIN_MODULES`).
- The module kit's context gains the host's record of who linked their account (`identities`: the
  platform's `/start` handshake writes it; a host with none refuses a listing and resolves no
  actor) and the host's name for the install's credential (`credentialRef`), which an owned file
  carries so it is redeemed on the same install.
- A team's own Telegram bot still has no signed inbound: it is registered without a secret token,
  so the door's unguessable URL stays its secret. Declaring one would refuse every existing bot.
- Slack is a module: `@lf/slack` (`modules/slack`). Nothing changes for a connected workspace: the
  same Web API requests and the same answers, held by a recording of the old adapter replayed
  against the module in process and as a process. The installer flow, the shared app's doors and
  their URLs are unchanged. Switching back is one line (`BUILTIN_MODULES`).
- Slack's webhook door now verifies under the module's declared signed inbound (`slack_v0`, the same
  header): a subscription whose signing secret is missing, blank or a placeholder is refused, where
  before an empty secret was a key like any other. Every subscription the platform created holds a
  generated secret, so none is affected.
- Outside the platform (lf, a module served as a process), Slack's `SLACK_MESSAGE` composition needs
  a model the host does not give a module yet, so it refuses by name; write the text instead.
### ev4-conncreds

- A separately run module's server secret belongs to its install; the provider credential belongs
  to the connection. `connect hs_alice using alice_hubspot` and `connect hs_bob using bob_hubspot`
  against one install: every call is signed with the install's server secret and carries the
  credential the connection names, refreshed by the host with the install's OAuth app, and a
  rotated token is written back to that same credential (compare-and-swap on the platform's
  row, lf's entry).
- Platform: a remote install can hold the host's OAuth app per declared credential (stored with
  its secret, never in the manifest). A provider credential is a `REMOTE` credential bound to its
  module (`app_id`) and to the declared credential it fills (new nullable column
  `external_service_credentials.declared_credential`; existing rows are untouched and read as
  before). Before this, `using` on a remote module could name only the install's own credential,
  and no module was sent a declared credential, so no saved movement depended on the old meaning;
  a run naming the install's own credential still means "no provider credential".
- Both checkers: a connection naming a credential bound to another module is refused
  (`MOV_CRED_WRONG_ADAPTER`, as before), and so, now, is one bound to a credential the module does
  not declare. The catalog snapshot carries the binding (`credentials.<name>.credential`,
  `adapters.<name>.declaredCredentials`); install secrets are never offered to `using`.
- lf: a module that declares a credential is connected with `using` (as on the platform); one
  that declares none is connected as itself once its install entry holds the server secret. A
  hand-written `external:` entry works as before. lf-host checks the same bindings, sends the
  connection's credential and signs with the install's secret, as the TypeScript `lf` does.

### r-small

- A team's own Telegram bot is now registered by the platform with a random secret token, and every delivery to it must carry that token (a missing or wrong one is refused). The shared bot is unchanged.
- `@lf/web` off the platform now reads plain PDF, PowerPoint and spreadsheet links through the file-text package; only LinkedIn profiles and gated document sources are still refused.
- The builtins handbook chapter's sections are headed by the v5 spellings (`builtins#Text.join`, `builtins#List.sum`); the language search still finds a function by its old name but never shows it.

## [v0.11.0] - 2026-10-12

Language version 4, **Luminous Owl**, arrives. New automations are written in it. The deploy check
moves an existing automation up to it when it validates cleanly there. An automation with an error,
or with a move-up warning (`MOV_MATCH_MISS_CONTINUES`, `MOV_HANDLE_UPDATED_IN_PLACE`,
`MOV_HANDLE_READ_FOUND`: the same text now does something different), stays on its version, shows
Review and lists the diagnostics, and behaves exactly as before. Read each warning, edit what
assumed the old behaviour, and upgrade with `upgradeAutomation`, acknowledging it.

### Language version 4, Luminous Owl: what breaks

Each item applies only to an automation on Luminous Owl (4). Versions 1 to 3 keep their old
behaviour exactly (proved by a version 3 conformance corpus). Every rule, with examples and
rewrites, is in the [Luminous Owl migration guide](docs/language/luminous-owl-migration.md).

- **A named `match` yields a handle or absent.** A miss binds absent and the block carries on. Why:
  a miss ending the enclosing scope was never the intent, and it made `match` useless as a lookup.
  Guard with `== null`, `!= null`, `EXISTS` or `ISNULL`. Unguarded use where a value is required is
  `MOV_ABSENT_REQUIRED`, and so is a `link` or `unlink` whose end may be absent. Move-up warning on
  every bound match, held until acknowledged: `MOV_MATCH_MISS_CONTINUES`.
  - An unnamed `match … { }` is `MOV_MATCH_UNNAMED`: write `existing = match … { … }` then
    `if existing != null { … }`.
  - `link a -[:e]-> { match … }` is `MOV_LINK_MATCH_BODY_RETIRED`: bind the match, then
    `if to != null { link a -[:e]-> to }`.
- **`created` and `committed` leave the write handle** (`MOV_HANDLE_FIELD_RETIRED`). Why: they made
  a write handle a different type from a read. `-[:@old]->` carries the pre-write record instead, so
  an automation can say honestly whether it created or matched, and what changed. `.created` becomes
  `NOT EXISTS(h-[:@old]->)`. `.committed` becomes `FIRST(h-[:@old]->) != h` (TRUE when the write
  landed; under `dry_run` a write that matched lands on the handle itself), or is dropped where
  `dry_run` is a literal on the instance. A `dry_run` create has an empty `@old`, so for a created
  record `!= h` alone does not say the write landed. `committed` remains in the run log.
- **`write org { … }` on a write handle updates the record `org` names in place.** `org` reads the
  new values below the line; before, it kept the values of its own write. Why: the handle names a
  record, so a write to it should change what it shows. Move-up warning
  `MOV_HANDLE_UPDATED_IN_PLACE`, held until acknowledged, on the unnamed form and on
  `x = write org { … }`, which names the same record.
- **Reading a field the write did not set, off its handle, reads the record as the write found it.**
  Before, it read what the system handed back from the write, often nothing. A field set with `?:`
  or `+:` counts as not set. Why: the handle names the record, so its fields are the record's.
  Move-up warning on each such read, held until acknowledged: `MOV_HANDLE_READ_FOUND`.

### Language version 4, Luminous Owl: new

- `-[:@old]->` on any write handle: empty when the write created (under `dry_run` too), a snapshot
  of the record as it stood when it matched, the handle itself under `dry_run` when the write
  matched (an in-place write included), and the previous handle after a second write. `@old` on a
  match handle, a traversal landing or a local node is `MOV_OLD_EDGE_NOT_A_WRITE`; any other `@name`
  is `MOV_ARTIFICIAL_EDGE_UNKNOWN`.
- The named match pattern: `existing = match … { … }` then `if existing != null { … }`.
- A write off a record found earlier (`x = write c { … }` on a traversal landing or a matched
  record) is a write handle, with `@old`.

### Changes to what a saved automation does (every language version)

These apply to every language version. Full text: the [migration guide's
appendix](docs/language/luminous-owl-migration.md#appendix-every-version-changes-in-full).

- The `else` arm of a null test narrows absence. It accepts only programs that were refused before.
- An adapter edge or collection whose name starts with `@` is left out of the catalog with a note,
  instead of failing the connection's `describe`.
- An Affinity identity candidate carries the organisation's or person's fields as Affinity holds
  them, not the asserted values.

### Fixed

- An awaited `parallel` or `race` whose arms are built at run time (`await parallel(arms)`) now
  binds its result as a value that nobody can type, as the same combinator does without `await`.
  Before, it was bound as a record, so writing it into a field was refused even when the arms
  returned values. Arms that return records are now accepted there too, because the result is still
  not typed from what its arms return. The same holds, as before, for a literal arm that returns a
  record (`await parallel([() => { return org }])`). Typing the result from its arms, so both forms
  are refused, is a follow-up.

### Security

- Data from a connected system or a webhook is always treated as data. Before, a value that copied
  the shape of one of the engine's internal objects could be run as part of the automation: a
  webhook body or a field answer could make the engine follow its edges and evaluate expression text
  it carried. The engine now marks its own objects in a way no data can carry. No automation
  changes, and there is no new language version.
- A record placed inside a value is now refused when the automation is validated, as a record placed
  directly in a field already was. This covers a write or match field (`MOV_WRITE_FIELD_TYPE`) and a
  plugin argument that takes structured data or declares no type (`MOV_CALL_ARG_TYPE`), with the
  record under a key of a dict, in a list, or in either arm of an `IF`. The message names where in
  the value the record sits. Before, such an automation validated, and the connector or plugin
  received the engine's internal description of the record, including the connection's schema and
  credential name, and passed it to the vendor. Write a field off the record in its place. For a
  record the automation wrote, you can instead spread the fields it was written with (`{ ...org }`).
  Passing a whole record to a plugin argument that takes structured data still hands the plugin the
  record's fields. This applies to every language version, with no new version:
  - An affected automation shows a Validation Issue at the next release's deploy check. Its runs
    fail with `MOVENG_CHECK` until the record is taken out of the value.
  - Operators will see one `[DeployCheck] PRESERVATION FAILURE` log line for each affected
    automation. This is expected for this release.
  - The class is not fully closed. On language versions 1 and 2 only, a record handed back by a
    function called inside an expression (`company: f()`, `summarise(data: { a: f() })`) is still
    accepted, and is a follow-up. Those versions do not type a call written inside an expression.
    Versions 3 and 4 refuse it.
- A file placed inside a value is now refused when the automation is validated, as a record is. A
  file goes only into a field that holds files. This covers a write or match field
  (`MOV_WRITE_FIELD_TYPE`) and a plugin argument that takes structured data or declares no type
  (`MOV_CALL_ARG_TYPE`). The file may be under a key of a dict, in a list, in either arm of an `IF`,
  in a dict that is spread, among the fields of a record handed whole to a plugin, or handed back by
  a function. A file written straight into a field that is not a file field is refused the same way,
  a text field included. The message says "a file, not a value" and names where in the value the
  file sits. Before, only a file written straight into a json field was refused; otherwise the
  automation validated, and the connector or plugin received the file's internal descriptor. Put the
  file in a file field, or put its text in its place (`READ(f)` inside a value,
  `COALESCE(READ(f), "")` for a whole field). A field that only takes files still refuses a record,
  in either arm of an `IF` or in a spread list. This applies to every language version, with no new
  version:
  - An affected automation shows a Validation Issue at the next release's deploy check. Its runs
    fail with `MOVENG_CHECK` until it is edited. Operators will see one
    `[DeployCheck] PRESERVATION FAILURE` log line for each affected automation.
  - Attio pulled a file out of any field of a record it was writing and uploaded it as an
    attachment. So a file written into an Attio text field worked by accident; it is now refused at
    validation. Write it into a file field instead.
  - Not closed yet, and follow-ups:
    - on language versions 1 and 2 only, a file handed back by a function called inside an
      expression, for the same reason as a record;
    - a file passed to a plugin argument typed text, or a dict holding a file passed to one
      (`tag(label: f)`, `tag(label: { a: f })`);
    - a dict holding a file passed to a plugin argument typed file (`ocr(doc: { a: f })`);
    - a file joined into a text (`"x${f}"`), which renders as `[object Object]`.
- A record or file reached through `COALESCE`, `IF … THEN … ELSE … END` or `MULTI`, through a
  `through [ … ]` stage, through an extraction input, or through `AT` on a record is now refused
  when the automation is validated, or rendered as its fields. Before, the checker could not see the
  record or file there, and the engine handed its internal object onward, to a connector, a plugin,
  an extraction prompt, or a lookup. This applies to every language version, with no new version:
  - `COALESCE`, `IF` and `MULTI` hold what their operands hold. A record or file in any arm is
    refused where the direct form is (`MOV_WRITE_FIELD_TYPE`, `MOV_CALL_ARG_TYPE`), as in
    `company: COALESCE(org, "x")`, `summarise(data: MULTI(org))` or
    `title: IF c THEN f ELSE "" END`. A name bound to one carries its arms, so
    `x = IF c THEN f ELSE org END` then `upload: x` is refused, and so is `x = COALESCE(org, "x")`
    then `company: x`. `AND` and `OR` always give true or false, so a record among their operands
    goes nowhere and is still accepted.
  - A `through [ … ]` stage's argument is held to what the plugin takes, as a plain call's argument
    is (`MOV_CALL_ARG_TYPE`). A record passed whole to an argument that takes structured data, or
    that declares no type, is handed the record's fields, as a plain call's is. Before, the stage
    was handed the engine's internal object.
  - An extraction prompt shows a record as its fields, as a JSON object, at any depth
    (`extract from [org]`, `extract from [{ a: org }]`). Before, the prompt showed the engine's
    internal object, including its handle and the connection it came from. A file input is read as a
    file, as before. Every record in an input is checked, at any depth and in any arm of an
    operator, and so is a record passed whole to a plugin argument that takes structured data or
    declares no type:
    - a record whose fields include a file is refused (`MOV_EXTRACT_CONTENT`, `MOV_CALL_ARG_TYPE`),
      because the prompt or plugin would receive the file's internal descriptor. Pass the file as an
      input of its own, or its text (`READ(f)`). This is decided by the record's type, so a record
      whose system has a file field is refused even when that field is empty;
    - a system's record, whose fields are read one at a time, is refused: pass a dict of the fields
      it needs. So is a connection (`extract from [crm]`);
    - a file inside an input (under a key) is refused: pass it as an input of its own.
    - The engine refuses all of these too (`MOVENG_UNSUPPORTED`), so a file's descriptor never
      reaches a prompt.
  - `MULTI(…)` of records or files now has the type of a list of them, so `FIRST(MULTI(org))` is the
    record `org` is, and the field rules apply to it. A `MULTI` of plain values stays untyped, as
    before. `FIRST`, `LAST`, `ONLY` and `AT` at an index over a list whose type says nothing
    (`MULTI(org, "x")`, `COALESCE([org], ["x"])`) may hand back any member, so a record or file
    among the members is refused where it lands.
  - An adapter instance written straight into a field (`company: crm`, or `x = crm` then
    `company: x`, in a write or a match) is refused with `MOV_WRITE_FIELD_TYPE`, as
    `company: { a: crm }` already was. This is older than this change.
  - `AT(r, key)` on a record is refused with `MOV_AT_RECORD_KEY` for any key that is not an index
    (`AT(org, "graph")`, `AT(org, k)`, `AT(COALESCE(org, "x"), "graph")`). A record is not a map;
    read a field with a dot (`` org.`Name` ``). Before, such a lookup read nothing or the engine's
    internal member.
  - An affected automation shows a Validation Issue at the next release's deploy check. Its runs
    fail with `MOVENG_CHECK` until it is edited.

## Earlier releases

Releases before v0.11 are kept one file per minor line, newest first:

- [v0.10.x](docs/changelog/v0.10.md) (v0.10.0 to v0.10.9)
- [v0.9.x](docs/changelog/v0.9.md) (v0.9.0 to v0.9.1)
- [v0.8.x](docs/changelog/v0.8.md) (v0.8.0 to v0.8.5)
- [v0.7.x](docs/changelog/v0.7.md) (v0.7.0)
- [v0.6.x](docs/changelog/v0.6.md) (v0.6.0 to v0.6.2)
- [v0.5.x](docs/changelog/v0.5.md) (v0.5.0)
- [v0.4.x](docs/changelog/v0.4.md) (v0.4.0)
- [v0.3.x](docs/changelog/v0.3.md) (v0.3.0)
- [v0.2.x](docs/changelog/v0.2.md) (v0.2.0)
- [v0.1.x](docs/changelog/v0.1.md) (v0.1.0 to v0.1.2)

[Unreleased]: https://github.com/listen-fire/listen-fire/compare/v0.18.0...HEAD
[0.18.1]: https://github.com/listen-fire/listen-fire/compare/v0.18.0...v0.18.1
[0.18.0]: https://github.com/listen-fire/listen-fire/compare/v0.17.2...v0.18.0
[0.17.2]: https://github.com/listen-fire/listen-fire/compare/v0.17.1...v0.17.2
[0.17.1]: https://github.com/listen-fire/listen-fire/compare/v0.17.0...v0.17.1
[0.17.0]: https://github.com/listen-fire/listen-fire/compare/v0.16.5...v0.17.0
[0.16.0]: https://github.com/listen-fire/listen-fire/compare/v0.15.3...v0.16.0
[0.14.2]: https://github.com/listen-fire/listen-fire/compare/v0.14.1...v0.14.2
[0.14.1]: https://github.com/listen-fire/listen-fire/compare/v0.14.0...v0.14.1
[0.14.0]: https://github.com/listen-fire/listen-fire/compare/v0.13.1...v0.14.0
[0.13.1]: https://github.com/listen-fire/listen-fire/compare/v0.13.0...v0.13.1
[0.13.0]: https://github.com/listen-fire/listen-fire/compare/v0.12.13...v0.13.0
[0.12.13]: https://github.com/listen-fire/listen-fire/compare/v0.12.12...v0.12.13
[0.12.12]: https://github.com/listen-fire/listen-fire/compare/v0.12.11...v0.12.12
[0.12.11]: https://github.com/listen-fire/listen-fire/compare/v0.12.10...v0.12.11
[0.12.10]: https://github.com/listen-fire/listen-fire/compare/v0.12.9...v0.12.10
[0.12.9]: https://github.com/listen-fire/listen-fire/compare/v0.12.8...v0.12.9
[0.12.8]: https://github.com/listen-fire/listen-fire/compare/v0.12.7...v0.12.8
[0.12.7]: https://github.com/listen-fire/listen-fire/compare/v0.12.6...v0.12.7
[0.12.6]: https://github.com/listen-fire/listen-fire/compare/v0.12.5...v0.12.6
[0.12.5]: https://github.com/listen-fire/listen-fire/compare/v0.12.4...v0.12.5
[0.12.4]: https://github.com/listen-fire/listen-fire/compare/v0.12.3...v0.12.4
[0.12.3]: https://github.com/listen-fire/listen-fire/compare/v0.12.2...v0.12.3
[0.12.2]: https://github.com/listen-fire/listen-fire/compare/v0.12.1...v0.12.2
[0.12.1]: https://github.com/listen-fire/listen-fire/compare/v0.12.0...v0.12.1
[0.12.0]: https://github.com/listen-fire/listen-fire/compare/v0.11.0...v0.12.0
[0.12.0-rc.10]: https://github.com/listen-fire/listen-fire/compare/v0.12.0-rc.9...v0.12.0-rc.10
[0.12.0-rc.9]: https://github.com/listen-fire/listen-fire/compare/v0.12.0-rc.8...v0.12.0-rc.9
[0.12.0-rc.8]: https://github.com/listen-fire/listen-fire/compare/v0.12.0-rc.7...v0.12.0-rc.8
[0.12.0-rc.7]: https://github.com/listen-fire/listen-fire/compare/v0.12.0-rc.6...v0.12.0-rc.7
[0.12.0-rc.6]: https://github.com/listen-fire/listen-fire/compare/v0.12.0-rc.5...v0.12.0-rc.6
[0.12.0-rc.5]: https://github.com/listen-fire/listen-fire/compare/v0.12.0-rc.4...v0.12.0-rc.5
[0.12.0-rc.4]: https://github.com/listen-fire/listen-fire/compare/v0.12.0-rc.3...v0.12.0-rc.4
[0.12.0-rc.3]: https://github.com/listen-fire/listen-fire/compare/v0.12.0-rc.2...v0.12.0-rc.3
[0.12.0-rc.2]: https://github.com/listen-fire/listen-fire/compare/v0.11.0...v0.12.0-rc.2
[v0.11.0]: https://github.com/listen-fire/listen-fire/compare/v0.10.9...v0.11.0
