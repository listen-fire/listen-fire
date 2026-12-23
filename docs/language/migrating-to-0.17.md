# Migrating to 0.17

0.17.0 opens a new compatibility key: it reads pins of `0.17.x` only. A project pinned to `0.16.x` is refused by name until it is upgraded, and keeps running on a 0.16 engine until then. `listen-fire upgrade` moves the pin once every file checks clean.

Three ideas run through the release:

- **A built in function is named for the type it works on.** `Number.sum` adds numbers and `Date.earliest` compares dates. No function does something different for each type it is handed.
- **An edge says how many records it holds.** A module declares it, and the checker types a read by it: a list over many, a value that may be absent over one or none, a plain value over exactly one.
- **A list is a list.** It is never absent, it is not one value, and it is not written into text.

## Contents

- [1. How the pin moves](#1-how-the-pin-moves)
- [2. `fire` and the other statement words are reserved](#2-fire-and-the-other-statement-words-are-reserved)
- [3. The standard library's names](#3-the-standard-librarys-names)
- [4. `ai(…)` is removed](#4-ai-is-removed)
- [5. How many records an edge holds](#5-how-many-records-an-edge-holds)
- [6. A read over many is always a list, and other runs that answer differently](#6-a-read-over-many-is-always-a-list-and-other-runs-that-answer-differently)
- [7. A list where one value is taken, and list membership](#7-a-list-where-one-value-is-taken-and-list-membership)
- [8. A list is never absent](#8-a-list-is-never-absent)
- [9. A list written into text, and a walk in no order](#9-a-list-written-into-text-and-a-walk-in-no-order)
- [10. No methods, and guarding what may be absent](#10-no-methods-and-guarding-what-may-be-absent)
- [11. A function a field offers](#11-a-function-a-field-offers)
- [12. Smaller changes](#12-smaller-changes)
- [13. For module authors](#13-for-module-authors)
- [14. For hosts](#14-for-hosts)
- [15. Plain text where an option or a date is taken](#15-plain-text-where-an-option-or-a-date-is-taken)
- [16. A field read off a date, a file or a list of them](#16-a-field-read-off-a-date-a-file-or-a-list-of-them)
- [17. The record before a write holds one record or none](#17-the-record-before-a-write-holds-one-record-or-none)
- [18. A whole program](#18-a-whole-program)
- [19. Diagnostic code index](#19-diagnostic-code-index)

## 1. How the pin moves

To upgrade, check the program under 0.17 and change each line the errors name. `listen-fire upgrade --check` lists, for every line that must change, an error with its code and the replacement to write, and writes nothing. An agent or a person makes each change from the error and this guide.

- `listen-fire upgrade` makes the changes that cannot alter what a program means: pure respellings. `--all` makes the rest, and each message says why that one was not made unasked. It leaves alone what has no rewrite. Each section below says which is which.
- The pin (`engine:` in `lf.yaml`) moves to `0.17.0` only when no file has an error and no upgrade warning without a rewrite stands (`--all` moves it once you have checked those). Nothing is moved by an ordinary edit.
- A run that is waiting when you upgrade keeps the pin it parked under, and 0.17 refuses to resume it by name (`MOVENG_LANGUAGE_VERSION`). Let waiting runs finish on 0.16 before you move the project.

## 2. `fire` and the other statement words are reserved

In 0.16 `fire` was a name like any other, and a parameter, function or alias could be called by a word that starts a statement. In 0.17 `fire` starts a new run (`fire Name(arguments)`), and no binding, parameter, alias, import or function is called by `fire` or by any other word that starts a statement: `listen`, `write`, `link`, `unlink`, `delete`, `refresh`, `await`, `extract`, `callback`, `if`, `else`, `return`, `import`, `export`, `shape`, `movement`, `function`, `edge`. `run` starts no statement and is a name like any other (a manual listen's function takes its invocation by it): `run = 5` binds.

| 0.16 | 0.17 |
|---|---|
| `function intake(fire: <w-[:Monster]->>) {` | refused (`MOV_V5_HIDES_BUILTIN`, suggesting `fired`) |
| `function intake(listen: <w-[:Monster]->>) {` | refused (the same code, suggesting `theListen`) |
| `function intake(fired: <w-[:Monster]->>) {` | clean |

- A field, a record's key, an edge or a string called `fire` or `listen` stays as it is.
- `upgrade` renames nothing. Rename the declaration and every read of it by hand. The refusal holds the pin.
- The statement itself is new: `fire review(monster)` starts a new run of the top level function `review` on the text the project holds now, and the firing run carries on. Why it exists is in the CHANGELOG and the handbook's chapter on handing off to a new run.

## 3. The standard library's names

In 0.16 `List.min(xs)` over dates checked clean and answered absent every time. In 0.17 each function is named for the type it works on, and the old name is refused with its rewrite. Where the third column says a rewrite waits for `--all`, the old answer differs from the new one for some value the program may hold, and the checker prints the difference with the error. A plain `upgrade` that leaves such a rewrite standing does not move the pin.

| 0.16 | 0.17 | `upgrade` |
|---|---|---|
| `List.sum`, `List.avg`, `List.min`, `List.max` over numbers | `Number.sum`, `Number.average`, `Number.smallest`, `Number.largest` | `--all` (the old calls read a member that is no number as 0, or answered a number that is not one, where the new ones answer absent; `avg`, `min` and `max` read an absent member as 0, `avg` also in its divisor, where the new ones skip it) |
| `List.min`, `List.max` over dates, or over date and times | `Date.earliest`, `Date.latest`, `DateTime.earliest`, `DateTime.latest` | `--all` (the old call never answered a date) |
| `List.sum`, `List.avg` over text or over members of unknown type; `List.min`, `List.max` over text | none: the message gives the remedy (sort and take the first, for text) | never |
| `TONUMBER(t)` | `Number.parse(t)` | `--all` (the old call read an absent value as 0 and the text "Infinity" as an infinity, where `Number.parse` answers absent for both) |
| `Number.round(x, 2)` | `Number.toPrecision(x, 2)` (`Number.round(x)` is whole numbers only) | `--all` (the old call ignored the 2) |
| `length(list)`, `LENGTH(list)`, `Text.length(list)` | `count(list)` | `--all`, inside a walk's brackets too (a list field a module hands back as empty text was 0 long, and `count` answers 1) |
| `EXISTS(xs)` over a list | `count(xs) > 0` | unasked |
| `sort(xs, key, direction)` over text | `Text.sort` | unasked |
| `sort(xs, key, direction)` over numbers | `Number.sort` | `--all` (a number field a module hands back as text was compared as text, and `Number.sort` reads it as a number) |
| `sort(xs, key, direction)` over dates, date and times | `Date.sort`, `DateTime.sort` | `--all`: a date field holding empty text sorted first and now sorts last; date and times were compared as text, which can order them differently. Never where the key's type is unknown |
| `Text.from(x)` of text | `x` | unasked |
| `Text.from(x)` of a number, a boolean | `Number.toText(x)`, `Boolean.toText(x)` | `--all` (a number or boolean field a module hands back as empty text was written as empty text, and the new calls write `"0"` and `"false"`) |
| `Text.from(x)` of a date | `Date.format(x, "YYYY-MM-DD")` | `--all` (a date field holding empty text was written as empty text, and `Date.format` answers absent for it) |
| `Text.from(x)` of a date and time | `DateTime.toIso(x)` | `--all` (the old call kept the text as held, and `toIso` writes it in UTC) |
| `Date.from(x)` of text | `DateTime.toDate(DateTime.parse(x))`, or `Date.parse(x)` where the text holds only a date | unasked |
| `Date.from(x)` of a date and time | `DateTime.toDate(x)` | unasked |
| `Date.from(x)` of a date | `x` | `--all` (a date field with no readable date answered absent, and is now handed on as held) |
| `DateTime.from(x)` of text | `DateTime.parse(x)` | unasked |
| `DateTime.from(x)` of a date | `DateTime.at(x, "00:00", "UTC")` | `--all` (the same field answered absent, and `DateTime.at` fails the run) |
| `DateTime.from(x)` of a date and time | `x` | `--all` (the old call wrote its text in UTC, and the value is now kept as held) |
| `Date.from(x)` or `DateTime.from(x)` of a value of unknown type | the same `parse` calls | `--all` (a number at run time was read as milliseconds) |
| `Date.from(x)` or `DateTime.from(x)` of a number or a boolean | none: no number is read as a date | never |
| `Number.parse(x)` of a number | `x` | `--all` (the old call answered absent for an infinite number) |
| `Number.parse(x)` of a boolean, a date or a date and time | none: it always answered absent | never |
| `Text.concat`, `fail`, `File.from` given a number, a boolean, a date or a date and time | the argument written as in the `Text.from` rows | `--all`, for the reasons of those rows |
| `Text.join(xs, s)` over numbers, booleans, dates or date and times | `Text.join(map(xs, (x) => Number.toText(x)), s)`, with the matching function | `--all`; inside a walk's brackets no closure can be written, and the message says to test the list after the walk |
| `Date.addDays`, `Date.daysBetween`, `DateTime.toIso`, `Date.format` given text | the argument wrapped in `Date.parse` or `DateTime.parse`; `Date.format(t, p)` is `DateTime.format(DateTime.parse(t), p)` | unasked |
| `Date.format(x, p)` of a date and time | `DateTime.format(x, p)` | unasked |
| `Date.addDays`, `Date.daysBetween`, `DateTime.at` given a date and time | the argument wrapped in `DateTime.toDate` | `--all` (the old call read the date written at its start, and `toDate` takes the UTC day) |
| `DateTime.at(x, …)` given text | the argument wrapped in `Date.parse` | `--all` (text that reads as no date failed the run, and now makes the answer absent) |
| `DateTime.toIso(x)` given a date | `DateTime.toIso(DateTime.at(x, "00:00", "UTC"))` | `--all` (the same field answered absent, and `DateTime.at` fails the run) |

- **Inside a walk's brackets a rewrite waits for `--all` where it changes whether the module is handed the WHERE** (a bare field read becomes a call, or the reverse). The module may then compare the value otherwise than a run does.
- `Date.sort` and the date rewrites assume a module's date is ten characters of ISO text, as its contract says. A module that hands back anything else now sorts it last, where 0.16 sorted it as text.
- `Number.sum` of an empty list is `0`. `Number.average`, `smallest`, `largest`, `earliest` and `latest` answer absent for an empty list, so a rewritten program can gain a new absent value to handle, and hold its pin until you do.

**A value the checker cannot type is refused by the functions that narrowed.** A field read off a JSON value, or a model's answer with no declared shape, has no type the checker knows. `Number.toText`, `Boolean.toText`, `DateTime.toDate`, `DateTime.format`, `Text.concat`, `File.from`, `fail`, `Date.addDays`, `Date.daysBetween`, `Date.format`, `DateTime.at` and `DateTime.toIso` refuse it (`MOV_BUILTIN_ARG_TYPE`), with no rewrite.

| 0.16 | 0.17 |
|---|---|
| `Number.toText(j.n)` with `j: <json>` | refused: "the checker cannot tell what this is" |
| `Number.toText(Number.parse(j.n) ?? 0)` | clean: read it first with `Number.parse`, `Date.parse` or `DateTime.parse`, or write `"${j.n}"` |

**A fold over members of the wrong type, or of a type the checker cannot tell, is refused.** `Number.sum(monster-[:Lair]->.Title)` sums text, so it is refused (`MOV_BUILTIN_ARG_TYPE`) with `map(monster-[:Lair]->.Title, (x) => Number.parse(x))` as the remedy.

## 4. `ai(…)` is removed

In 0.16 `ai("…")` asked a model that saw only the prompt's text. In 0.17 it is refused (`MOV_V5_SPELLING`), with no rewrite. Where data is fed in, declare a node whose described field is what you want, and read it with `extractOne`. Where none is, write the text itself.

| 0.16 | 0.17 |
|---|---|
| `Title: ai("Greet ${monster.Name}")` | `Title: extractOne([monster.Name], Greeting)?.text ?? "hello"` with `node Greeting: "a greeting for the monster" { text: <text> "one friendly line" }` |

- `upgrade` keeps the call as written and holds the pin.
- `extract` returns a list and `extractOne` one value or absent, so a required field takes the read with `??`.

## 5. How many records an edge holds

In 0.16 every walk was a set of records. In 0.17 a module may say an edge holds one or none, or exactly one, and the checker types a read by it.

| The edge holds | `m-[:E]->.F` is | `m-[:E]->?.F` is |
|---|---|---|
| many (the default) | a list of `F` | a list of `F`: the `?` changes nothing |
| one or none | refused (`MOV_ABSENT_REQUIRED`) | `F`, or absent |
| exactly one | `F` | `F` |

| 0.16 | 0.17 | `upgrade` |
|---|---|---|
| `"From ${monster-[:Home]->.Title}"` over an edge that holds one or none | `"From ${monster-[:Home]->?.Title}"` | unasked |
| `"From ${monster-[:Lair]->.Title}"` over an edge that holds many | refused (`MOV_TEXT_PART_LIST`); write `"${only(monster-[:Lair]->)?.Title}"`, which fails the run where the edge holds more than one | `--all` |
| `"${only(monster-[:Home]->)?.Title}"` | still clean | left as written |
| `"${monster-[:Den]->.Title}"` over an edge that holds exactly one | clean | nothing to change |

- `only(…)` and `first(…)` around a walk stay accepted and change nothing for an edge that holds one or none. `last(…)` is written `List.last(…)` (`MOV_V5_SPELLING`). Over an edge that holds many and comes back in no order, `first` and `List.last` are refused (section 9).
- A walk of several hops holds many if any hop holds many. Otherwise it may be empty if any hop may be empty.
- A `WHERE` or a `LIMIT` in the brackets of an exactly one edge makes it one or none. A backwards hop holds many.
- `?.` reads one field. `monster-[:Home]->?.Title.Foo` does not parse (`MOV_EXPR_PARSE`). To read two fields deep (`.Extra.Owner`) over an edge that may be empty, name the record and test it first: `x = monster-[:Home]->`, then `exists(x)`, and read `x.Extra.Owner` where it holds one.
- A name bound to an edge that may be empty must be tested before it is read through, whatever bound it (`MOV_ABSENT_REQUIRED`): `h = monster-[:Home]->` then `h.Title` is refused, and `h?.Title` is clean.
- A walk off a record you hold by name (`d = monster-[:Den]->`, then `d-[:Site]->`) is counted by the type the catalog says the edge's far end is, not by a type the module stamps on the record. Where the module stamps a Monster on what the catalog calls a Note and answers two records for `Site`, which the catalog says holds exactly one, the run now fails at that hop (section 13).
- A module's count that is wrong now fails the run, not the check (section 13).

## 6. A read over many is always a list, and other runs that answer differently

In 0.16 a field read over an edge that holds many gave one value for one record, a list for several, and nothing for none. In 0.17 it is a list in every case, `[]` for none and `["a"]` for one. A program that still checks clean under both can run differently:

- `List.includes(monster-[:Lair]->.Title, "a")` over one record answers right. In 0.16 it was handed one text and answered false.
- `map(monster-[:Lair]->.Title, …)` over none or one record runs. It failed the run in 0.16.
- Written into a list field, a read over none writes `[]` (it wrote nothing before). Written into a field that takes any data, it writes a list for none and for one.
- A field of a record held in a field, read off a walk (`monster-[:Lair]->.Extra.Owner`), runs, one value for each record. In 0.16 the engine refused it at run time.
- `count(monster-[:Lair]->.Counts)`, where `Counts` is a list field, counts the lairs: it is a list of lists, one for each lair.

Other runs answer differently as well, and the checker says nothing about them. Each item is the smallest case.

- **Run time: a walk with a LIMIT and a filter its module does not apply whole.** `game-[m:Messages WHERE m.Subject != "x" ORDER BY m.Date LIMIT 5]->`, over a module that filters `Subject` by `==` only. 0.16 told the module to stop at 5. The module stopped at its first 5, the engine kept those that pass the WHERE, and the walk answered fewer than 5 records, or none. 0.16.x has the same fault. 0.17 answers the first 5 that pass.
  - The LIMIT goes to the module only when the walk has no WHERE, or its WHERE is an `AND` of comparisons, each of one field of the record by an operator the module declares for that field. Each value is written in the program or held in a name: a template, a `?:` or arithmetic withholds the LIMIT. A module that declares nothing about its filters is sent no LIMIT with a WHERE: the engine filters and cuts.
  - A comparison against `null` (`x.A == null`), a comparison written with the value on the left (`1 == x.A`), a spread in a list, and a bare ambient value such as `@current_date` (`x.Date >= @current_date`) also withhold the LIMIT. The same date held in a name first (`since = Date.addDays(@current_date, -30)`) is sent.
  - An `OR` withholds the LIMIT. For one of several values, write `d.Stage IN ["Won", "Lost"]`.
  - Otherwise the engine reads what the edge answers, filters, orders and limits itself. An answer can only gain records that were wrongly missing.
  - A bundled module that matches a test more loosely than the engine does returns all its matches, and the engine cuts. Gmail's search for ``m.Subject == "Invoice"`` also finds "Invoice 12", so Gmail reads up to 100 messages and the engine keeps the first ones whose subject is exactly "Invoice". Each module's handbook section says which tests it applies exactly.
  - Such a walk reads the whole edge and does not stop once it holds N records. A module outside this repository that pages and honours `limit` is called for every page of the edge, where it was called for the first page.
  - What that costs, with Dealroom as the example. This walk was one request in 0.16, and it answered the wrong companies: Dealroom took the first 5 by name and the engine then dropped the seed ones.

    ```
    dealroom-[c:Companies WHERE NOT (c.`Growth Stage` == "seed") ORDER BY c.Name LIMIT 5]->
    ```

    In 0.17 a `NOT` is not a test the module is known to apply, so the LIMIT is withheld and the module reads every company on the edge, 100 at a time. The Dealroom module fails the run once it is asked for a row past 10,000, with `Dealroom paging past 10000 results … Write the WHERE in a form Dealroom applies (for Growth Stage, == or IN) so the walk stops at its LIMIT …`. A LIMIT on this walk does not avoid that, since the LIMIT is what is withheld.
  - The remedy is a WHERE the module declares for that field and applies exactly. Dealroom does so for `==` and `IN` on `Growth Stage`, and no form of it says "not seed" (`!=` and `NOT` are not declared). Name the stages you want instead, with a list the program holds. That is one request for 5 companies. The module does not list the stages it knows, so write them as Dealroom spells them.

    ```
    dealroom-[c:Companies WHERE c.`Growth Stage` IN stages ORDER BY c.Name LIMIT 5]->
    ```
- **Run time: a list a module leaves out reads `[]`, at every depth.** A list field the catalog declares never absent, left out or answered null by the module, reads as `[]` in a record held in a field and in a list's members too, by the type the catalog gives where the walk lands. `count(x.Extra.Items) == 0` is true where `Extra` is there and lacks `Items`; in 0.16 `Items` was absent. Records walked off a connection (`game-[:notes]->`) are read as the collection's target type, whatever type the module stamps on them. A listen's filter reads the same, so `listen to store-[x:Book WHERE count(x.Mark?.Items) == 0]-> fire m` now fires where it was skipped.
- **Run time: a field the module said it could not read stays unread.** An arrival can name a field its module could not read. It is never filled: `x.Tags` is absent, and `[...x.Tags, "n"]` fails the run (`'...' splices a list's members into a list, and this value is null`), where filling would write `["n"]` over a list nobody read. After `refresh`, it stays unread unless the refresh answered a value for it.
- **Run time: a list written to a list field is sent as a list.** The field is a list in the catalog, but the module's `describe` leaves out `many`. 0.16 joined the list into one text with `", "`. No bundled module's field changes.

## 7. A list where one value is taken, and list membership

A list is not one value. In 0.16 these checked clean and compared or wrote the list's members one by one, or wrote nothing. In 0.17 each is refused.

| 0.16 | 0.17 | `upgrade` |
|---|---|---|
| `Title: monster-[:Lair]->.Title` into a text field | refused (`MOV_WRITE_FIELD_TYPE`): read one record with `only(…)?.Title`, or join the list | `--all`, where the read fits the place (a required field cannot take an absent value, so you choose) |
| `monster.Tags == "lead"`, and `c.Categories == "Lead"` or `!= "Lead"` inside a walk's brackets | refused (`MOV_COMPARE_TYPE_MISMATCH`): `List.includes(monster.Tags, "lead")`, and `NOT List.includes(c.Categories, "Lead")` | `--all` (the old test compared each member; a comparison with one value does not) |
| `[...tx]` with `tx` one text or one record | refused (`MOV_LIST_SPREAD_NOT_A_LIST`): write it as a member, `[a, tx]`, or spread a list | none |

`CONTAINS` is retired everywhere. Inside a walk's brackets every `IN` is retired too, except a field of the hop's record on the left against a list that reads nothing off the record (`d.Stage IN ["Won", "Lost"]`). One spelling tests membership inside brackets and outside, each `MOV_V5_SPELLING`:

| 0.16 | 0.17 | `upgrade` |
|---|---|---|
| inside brackets: `m.Labels CONTAINS "urgent"`, `"urgent" IN m.Labels`, `v IN xs` with `xs` typed a list | `List.includes(m.Labels, "urgent")` | unasked |
| outside brackets: `monster.Tags CONTAINS "urgent"` over a list | `List.includes(monster.Tags, "urgent")` | `--all` |
| `m.Tags CONTAINS m.Name`, a value that itself reads the record | `List.includes(m.Tags, m.Name)` | `--all` |
| `m.Subject CONTAINS "invoice"` | `Text.includes(m.Subject, "invoice")` | unasked |
| `"u" IN m.Name` inside brackets, `v IN <text>` | `Text.includes(m.Name, "u")` | `--all` (in 0.16 it never matched) |
| `x CONTAINS v` or `v IN x` where `x` is JSON or of unknown type | none: the message names both calls | never |
| `d.Stage IN ["Won", "Lost"]` | unchanged | |

- Why: one spelling for one test, and a module takes a list filter the same way however it is spelled (section 13).
- A list field filtered by membership over an unbounded source (one a module reads only through filters it declares) is refused (`MOV_HOP_FILTER_UNSUPPORTED`, or the warning `MOV_HOP_FILTER_RESIDUAL` when another test in the WHERE narrows the walk) unless its module declares `contains` for the field. The refusal offers two remedies: the module declares `contains` for `Folders`, or the walk leaves the test out of its WHERE and its records are kept after it with `filter(…, (m) => List.includes(m.Folders, "a"))`. On a walk with a LIMIT it offers only the first ("Only a module that declares `contains` for `Folders` can filter by it"), since a test kept after the walk would apply to the records the LIMIT took.
- A program over a module outside this repository that filters a list field without declaring `contains` for it can be refused now. Its author adds the declaration (section 13).
- Over an unbounded source a membership test whose list is not a field of the record (one read on through a field, off another hop's record, or written in the program) is refused the same way, since it cannot be sent. A name the program holds is a variable: `d.Stage IN stages`, with `stages = ["Won", "Lost"]`, is sent to the module with the list written out. A list that holds an absent member or a record is not sent, and the engine applies the test.
- A bare name inside the brackets is a variable from outside the walk, and a field is read through the hop's alias (`d.Stage`). A bare field beside a retired `IN` draws one error, not two: "a walk's field is read through the hop's alias: `d.Stage`", and `upgrade` applies it unasked.
- A list compared with a text that is no option of its field is refused for the unknown option (`MOV_ENUM_UNKNOWN_VALUE`), as any unknown option is.

## 8. A list is never absent

An empty list is not absent. In 0.16 `walk.F ?? "none"` took the fallback for no record. In 0.17 the list is `[]`, so the fallback is never taken, and the checker refuses the line (`MOV_LIST_NEVER_ABSENT`).

| 0.16 | 0.17 |
|---|---|
| `coalesce(monster-[:Lair]->.Title, ["none"])` | refused: a fallback after a list is never taken |
| `monster-[:Lair]->.Title == null` | refused: always false |
| `monster-[:Lair]->.Title ? "a" : "b"` | refused: a list is always true, even empty |
| `exists(ys)` with `ys` a list | refused: always true; `exists(monster-[:Lair]->)` on the walk itself stays clean |
| `exists(none)` with `none = monster-[c:Lair]-> { return c.Title }`, a name that holds a block's returned records | refused: always true; test `count(none) == 0` |
| `count(monster-[:Lair]->.Title) == 0 ? "none" : "some"` | clean: ask whether it is empty by counting |

- Use `count(xs) == 0` and `count(xs) > 0`. The same holds for `Text.split(…)` and a list written in place.
- A list field of a record that may be absent (`text[] | null`) keeps its old behaviour.
- A list field a module leaves out of a record, or answers as null, reads as `[]` in a run and in a listen's filter, unless the catalog marks the field possibly absent. In 0.16 it was absent: `x.Tags == []` was false and `map(x.Tags, …)` failed the run (section 6).
- `upgrade` rewrites `exists(map(…))` and `exists(filter(…))` unasked: `exists(map(monster.Tags, (t) => t))` becomes `count(map(monster.Tags, (t) => t)) > 0`, the answer 0.16 gave, and it checks clean.
- For any other list that is never absent it offers no rewrite, since the meaning differs. `exists(Text.split(n.Title, ","))` stays as written, and the message names `count(Text.split(n.Title, ",")) > 0`. Write the test the program means.

## 9. A list written into text, and a walk in no order

In 0.16 `"${xs}"` wrote a list's members with commas and no space, and `Text.concat` did the same. In 0.17 a list is refused in text (`MOV_TEXT_PART_LIST`).

| 0.16 | 0.17 | `upgrade` |
|---|---|---|
| `"tags: ${Text.split(monster.Name, ",")}"` | `"tags: ${Text.join(Text.split(monster.Name, ","), ",")}"` | unasked for a list of text |
| `Text.concat("a", monster.Tags)` | `Text.concat("a", Text.join(monster.Tags, ","))` | unasked for a list of text, which answers as 0.16 did (a comma, no space) |
| `"${monster-[:Lair]->.Title}"` | `Text.join(…)` once the walk is ordered, or `only(monster-[:Lair]->)?.Title` where it holds one | `--all` writes the `only(…)` form |

- `upgrade` rewrites only a list of text. For a list of numbers, dates, booleans or text that may be absent, even with `--all`, it writes nothing and the message names the form to write by hand: `Text.concat("a", Text.join(map([1, 2], (x) => Number.toText(x)), ","))`, with `Boolean.toText` or `Date.format(x, "YYYY-MM-DD")` in place of `Number.toText` for the other kinds. For text that may be absent, write `Text.join(xs, ",")`, which skips an absent member where the text wrote it as empty text.
- A walk read in no particular order cannot be joined, nor handed to `first`, `List.last`, `xs[0]` or `reduce` (`MOV_FOLD_NEEDS_ORDER`): add `ORDER BY l.Title` on the hop, or write `only(…)` where you mean the one that matched.
- A hop that holds many after a hop in no order leaves the walk in no order, ordered or not. An ordered hop followed only by hops that each hold one keeps its order.

## 10. No methods, and guarding what may be absent

| 0.16 | 0.17 |
|---|---|
| `monster.Name.lower()` | refused (`MOV_FUNCTION_UNKNOWN`): `Text.lower(monster.Name)` |
| `x = monster-[:Home]->` then `x.Title` | refused (`MOV_ABSENT_REQUIRED`): `x?.Title`, or test `x` first |
| `Title: null` into a required field | refused (`MOV_ABSENT_REQUIRED`): write a value that is there |
| `c.Previous?.Score + 1`, or `Name: c.Previous?.Name` into a required field, where `c.Previous` may be absent | refused (`MOV_ABSENT_REQUIRED`): `(c.Previous?.Score ?? 0) + 1`, `Name: c.Previous?.Name ?? "unknown"`, or `if (exists(c.Previous)) { … }` |

- A call after a dot, on a record or a walk, is refused wherever it stands, a write's field value included. Call the function by name with the value as its first argument. The message writes the call when exactly one function fits.
- A record that may be absent is guarded whatever bound it: a name, a function's answer, a conditional (`flag ? only(w) : null`).
- `x?.F` through a record that may be absent is typed `T | null`, so it is no more a present value than the record was. Where `?.` would itself be refused again, the message offers no `?.` fix. It says "`c.Previous?.Score` would be absent there too", prints a fallback to write (the value after `??` is an example: write the one the program means), or the guard `if (exists(c.Previous)) { … }`. Reads that overlap print only the guard. `upgrade` stops at such a read.
- `Kind: null` into a field that is not required is clean.

## 11. A function a field offers

A module's field may offer functions as its value. Slack's message text offers `SLACK_MESSAGE`, which writes a message in the shape Slack asks for.

| 0.16 | 0.17 |
|---|---|
| `x = SHOUT("a", monster.Name)` | refused (`MOV_FUNCTION_UNKNOWN`), naming the field that offers it |
| `Title: SHOUT("say hi to", monster.Name)` | clean, as in 0.16: a field's function, by its plain name, as that field's value |

- In 0.16 the first line checked clean and failed the run.
- Inside a closure's body in that value, `Title: Text.join(map(ys, (y) => SHOUT(y)), ",")`, the call is refused too (`MOV_FUNCTION_UNKNOWN`), though it stands in the field's value. Call it directly in the value, outside the closure.
- A catalog built before 0.17 carries no offered functions, so the call is refused until the host rebuilds it (section 14).

## 12. Smaller changes

- **An old spelling in a listen, await or block head is refused like anywhere else.** `listen to w-[m:Monster WHERE LOWER(m.Name) == "dragon"]->` is refused (`MOV_V5_SPELLING`) and written `Text.lower`. `upgrade` rewrites it: the safe spellings unasked, the rest with `--all`.
- **A field read off a list of texts or numbers is refused.** `titles = map(posts, (p) => p.Title)` then `titles.Title`, or `titles.Title == null`, checked clean in 0.16. In 0.17 each is `MOV_TEXT_HAS_NO_FIELDS`: "'titles' is a list of texts, and a text has no fields — 'Title' is not something its members hold. Use the members themselves ('titles'), or read 'Title' off the records the texts came from". Write `titles` where you meant the texts, or read `Title` off `posts`.
- **A field read off a value with no record is typed from that value alone.** With `j` a JSON value and `x = 5` in scope, `j.x` was a number. It is a value the checker does not know. A sort keyed on it is now refused.
- **`members(<T>)` is the list of its type's options wherever it is bound to a name.** `first(theses) == "Bogus"` is refused, since `"Bogus"` is no option.
- **A date and time with a space between date and time keeps its time.** `DateTime.parse("2026-03-12 10:00:30+01:00")` is `"2026-03-12T09:00:30.000Z"`, where 0.16 answered midnight.
- **Node 24.20 or later is needed**, for every package.

## 13. For module authors

A module declares, for each edge in its schema:

| The module declares | The edge holds |
|---|---|
| `cardinality: 'many'` | any number |
| `cardinality: 'one'` | at most one record |
| `cardinality: 'one'` and `neverEmpty: true` | exactly one record |

- **The engine now fails the run when the module answers otherwise.** In 0.16 the count was never checked. The failure says what was declared and that the declaration or the data is wrong:
  - an edge that holds one or none answered two: `'Monster-[:Home]->' answered 2 records for the Monster 'm1' in module 'world', and the module declares the edge holds one record or none. The module's declaration or its data is wrong: a walk over this edge cannot be read as many.`
  - an edge declared exactly one answered none: `… answered no record for the Monster 'm1' …, and the module declares the edge holds exactly one record. The module declares the edge is never empty, so its declaration or its data is wrong.`
  - a hop off a record the walk already holds is counted by the type that record is read as: the type the catalog lands it as, or, where the hop that reached it has a WHERE that selects one member of that type (a field that tells members apart compared with a written text, `le.listName == "Pipeline"`, or the host's narrowing of that WHERE), that member. So `d = monster-[:Den]->` then `d-[:Site]->` answering 2 fails the run at that hop, naming the Note the catalog says it is: `'Note-[:Site]->' answered 2 records for the Note 'note-A' in module 'world', and the module declares the edge holds exactly one record. …`
  - a walk read as one record through several hops reached two: `'Monster-[:Den]->-[:Site]->' reached 2 records for the Monster 'm1' in module 'world', and the module declares each edge along it holds at most one record. … a walk read as one record cannot hold many.`
- Declare `neverEmpty` only where the vendor guarantees the record. Never derive it from `required`: `required` is a rule about writing, and a record saved before the rule has none.
- `neverEmpty` beside `cardinality: 'many'` is refused when the module is described, saying why.
- A module that reads a vendor's history answers only the current value on an edge that holds one. Attio's reference attributes skip a value marked no longer active.
- Answer a declared list field as a list, `[]` when it is empty, never left out. The engine reads a missing one as `[]`, but a module that knows should say so. A field the module could not read at all is named in the arrival's `unknown`, and the engine leaves it unfilled.
- A record that is missing on an edge that holds exactly one answers none, never an error. The engine's count message then names the edge. Throw only for a real failure.
- List membership reaches a module as op `contains` with the list field on the left, whichever way a program spells it (section 7), where the value reads nothing off the record. A module that may run beside an older core also accepts op `in` with the value on the left, and treats the two alike.
- A list field a program filters by membership must declare `contains`, or a walk filtering on it is refused (section 7).
- `filterOperators` declares exactly the operators the module pushes, each with its real meaning. A vendor term that means membership is pushed for membership only. The engine sends a LIMIT only where these declarations cover the whole WHERE (section 6), so an operator declared and not applied makes the module cut its answer before the engine's own test. Take the LIMIT only when the module applied every test of the WHERE exactly, for every value: case, partial words, bounds and units. Otherwise return every match, up to the module's own caps, and the engine filters and cuts.
- A webhook door answers 400 only for a body it cannot parse. A verified delivery it will not use answers 2xx with a logged reason, since a vendor retries a 400 for days.
- Two fields that share a display name: a write is refused when any of them is required and missing, as the engine fails it.
- A field's `functions` (section 11) reach the checker; a module need do nothing more than list them.
- Where an edge's count depends on data that arrives whole, refuse a delivery that breaks it at the door, as Stripe does for a delivery whose object is not the kind its event names.

## 14. For hosts

- The catalog carries two more optional members, so the catalog snapshot stays version 3: `holds` on an edge (`"one"` or `"oneOrZero"`; absent means many) and `fieldFunctions` on a writable root (the names each field offers). See [the snapshot](../contracts/catalog-snapshot.md).
- **A host that sends neither gets every edge as many, and every field function refused by the check.** A program that reads `m-[:E]->.Name` in text then checks clean under `listen-fire` and is refused on that host. Pass the counts through.
- A run parked under a 0.16 pin is refused by name on resume (section 1).
- **The plain model entry is gone: delete `llm.client`.** `ai(…)` was its only caller, so no 0.17 program reaches it. A host that passed `llm: { client, extractCall }` passes `llm: { extractCall }`; `pricedModels({ client, extractCall })` is `pricedModels({ extractCall })`. A TypeScript host that still passes `client` fails to compile. With `@listen-fire/anthropic`, delete `makeAnthropicLlmClient` and keep `makeAnthropicExtractCallClient`. A host over the wire stops serving `llm.client.call`, which the engine no longer sends. Extraction asks `llm.extractCall.call`, as before ([host-families.md](../contracts/host-families.md)).
- **A run parked by 0.17 is checked on resume by the types its values had when it parked.** The engine saves each value's type in the parked state (`declared`, and `heldTypes: 1` when none was missed), and a host never writes them ([park-state.md](../contracts/park-state.md)). A plain value the run holds keeps its saved type, and code still ahead of the run is checked against the systems as they are now. A field that changed type while the run waited can therefore refuse the resume where 0.16 let it through: a close date held as text, compared after the wait with the same field read again as a date. The refusal is `MOVENG_CHECK`, naming each blocking error and its line ([host-families.md](../contracts/host-families.md)). A state without the saved types gets the whole text check, as before.
- A parked run's state may carry two new optional members on a record the run holds: `declaredType`, the type the catalog lands it as (section 5), and `unknown`, the fields its module said it could not read (section 6). A state without them resumes as before ([park-state.md](../contracts/park-state.md)).
- The program tree that crosses to a host carries `"spelled":"call"` on a membership written as a call (`List.includes(xs, v)`), and nothing on the retired operator, so a host tells the two apart by it.
- A host that judges a listen's filter itself must fill a declared list field that an arrival leaves out as `[]`, at every depth and by the type the catalog gives the record, as the engine's judge does. A field named in the arrival's `unknown` is left unfilled, and a filter that reads it is undecided.

## 15. Plain text where an option or a date is taken

In 0.16 `Stage: t`, with `t` any text, checked clean where `Stage` is an option with fixed choices ("Seed", "Series A"), and so did any text written into a date field. The module refused the value at run time, or stored text that was no choice and no date. In 0.17 each is refused, as TypeScript refuses a `string` where `"Seed" | "Series A"` is asked for.

A choice is written inline, or held by a name whose type says so. The checker does not follow a name to find which written texts it holds: `s = flag ? "Seed" : "Series A"` makes `s` text.

| 0.16 | 0.17 |
|---|---|
| `Stage: t` | refused (`MOV_ENUM_PLAIN_TEXT`): write the choice inline, as `Stage: flag ? "Seed" : "Series A"` |
| `s = flag ? "Seed" : "Series A"`, then `Stage: s` | refused the same way: type the variable, `s: <crm-[:Company]->.Stage> = flag ? "Seed" : "Series A"` |
| `Tags: map(xs, (x) => x.Hot ? "Hot" : "Warm")` | refused the same way: declare the closure's return, `map(xs, (x): <Thesis> => x.Hot ? "Hot" : "Warm")` |
| `Stage: "${t}"`, `Stage: other.Name` | refused the same way |
| `Stage: flag ? "Seed" : "Bogus"`, `Stage: other.Stage ?? 7` | refused (`MOV_ENUM_UNKNOWN_VALUE`), naming `"Bogus"` or `7`, as `Stage: "Bogus"` is |
| `Tags: ["Hot", t]` into a list of options | refused the same way, for `t` |
| `Stage: d.Phase`, where `Phase` has a choice "Exit" that `Stage` lacks | refused (`MOV_ENUM_UNKNOWN_VALUE`), naming "Exit": compare the value and write a choice |
| `Stage: n`, `Stage: flag`, `Stage: other.Founded` | refused (`MOV_WRITE_FIELD_TYPE`): a number, a boolean, a date or a date and time is no choice |
| `Stage: other.Source`, where `Source` may hold more choices than it lists | refused (`MOV_ENUM_PLAIN_TEXT`): such a value may be any text |
| `Founded: t` into a date field | refused (`MOV_DATE_PLAIN_TEXT`): `Founded: Date.parse(t) ?? @current_date`, or `Founded ?: Date.parse(t)`; a date and time is `DateTime.toDate(a)` |
| `Stage: "Seed"`, `Stage: other.Stage`, `Stage: flag ? "Seed" : "Series A"`, `Founded: "2026-01-01"` | clean |

- A variable declares its type as a parameter does, or borrows a field's by path, naming the record as an extraction field does. The record is named as the catalog lists it, not the edge: `Company` in this guide's examples, `Companies` in Attio's catalog. For example: `s: <Thesis> = …` (with `type Thesis = <"Hot" | "Warm">`), `stage: <crm-[:Company]->.Stage> = …`. The value must fit the type (`MOV_BINDING_TYPE` otherwise), and the name has the type. A declared type says the value may be absent with `| null` as its last member, on a parameter, a return or a typed variable: `<number | null>`, `<Thesis | null>`, `<crm-[:Companies]-> | null>`, as TypeScript's `number | null`. Such a value is read as any value that may be absent is: `x ?? 0`, `if (x != null) { … }`, `x?.Name`. A list takes no `| null` (an empty list is the absent list, section 8). From 0.17.1 a record type written out in full takes one (`<{ a: number } | null>`), and so does a union of records.
- Written choices fit wherever a type is declared: a write's field, a typed variable, a typed parameter's argument (`f(flag ? "Seed" : "Series A")`) and a `return` under a declared return type, of a function or a closure (`function pick(flag: <boolean>): <Stage> { return flag ? "Seed" : "Series A" }`, with `type Stage = <"Seed" | "Series A">`). They fit through `? :`, `??`, parentheses and list literals, nested ones included.
- A written choice inside a record literal fits the member's declared type, in the same four places:

  ```
  r: <{ stage: Stage }> = { stage: flag ? "Seed" : "Series A" }
  f({ stage: "Seed" })   # f(r: <{ stage: Stage }>)
  ```
- One fit holds in all four places: a value fits an option when every value it can hold is among the choices, in any order. An option with fewer choices fits; one with a choice the type lacks is refused, naming the choice (`MOV_ENUM_UNKNOWN_VALUE`).
- A written `null` no longer fits a declared type that cannot be absent, in a typed variable (`s: <Stage> = null`, `MOV_BINDING_TYPE`), an argument to a typed parameter (`f(null)` where the parameter is `<number>`, `MOV_CALL_ARG_TYPE`) and a `return` under a declared return type (`MOV_RETURN_TYPE`). A record type takes it no more than a value type does (`w: <crm-[:Companies]->> = null`). A value that may be absent was already refused there; `<json>` still takes `null`. Each refusal names both remedies: fill the value (`x ?? …`), or declare the type as one that may be absent:

  ```
  function findScore(name: <text>): <number | null> {
    if (name == "Acme") { return 42 }
    return null
  }
  score = findScore("Initech") ?? 0
  ```
- A record that may be absent is refused as an argument to a record parameter that cannot be absent (`MOV_CALL_ARG_TYPE`), written inline or held in a name, as it already was in a typed variable and a `return`. 0.16 took `g(only(…))` written inline. Fill it, or declare the parameter `<… | null>`:

  ```
  g(only(crm-[:Companies]->) ?? fail("no company"))   # g(c: <crm-[:Companies]->>)
  h(only(crm-[:Companies]->))                          # h(c: <crm-[:Companies]-> | null>)
  ```
- A `null` handed to a module's function in a `WHERE`, of a `listen` and of a walk, is refused (`MOV_ABSENT_REQUIRED`), written or held in a name; 0.16 warned (`MOV_CALL_ARG_TYPE`). A value that may be absent was already refused there. Give the function a value:

  ```
  listen to c-[m:Messages WHERE team.isMember(null)]-> fire heard
  ```
- A function or closure with no declared return answers what all its `return`s answer together, as `c ? a : b` answers its two arms. One that returns `null` on some path, or can reach its end without a `return`, answers a value that may be absent, whatever the order of its returns. 0.16 typed its call as present, or left it untyped where the `null` came first. A function one of whose returns the checker cannot type (a field read off a JSON value) now has an untyped answer whatever the order of its returns; 0.16 left it untyped only when that return came first. Where a present value is taken, the answer is now refused (`MOV_BINDING_TYPE`, `MOV_CALL_ARG_TYPE`, and `MOV_ABSENT_REQUIRED` for a read without `?.`). Fill it, or declare the return `<… | null>`. With `function early(flag: <boolean>, d: <number>) { if (flag) { return null } return d }`:

  ```
  w: <number> = early(flag, d)          # refused: early may answer null
  w: <number> = early(flag, d) ?? 0     # filled
  w: <number | null> = early(flag, d)   # or allowed to be absent
  ```
- A typed variable, an argument and a `return` now hold a value to a declared type by one fit, so a value gets the same verdict in each (`v: <T> = …`, `f(…)`, `return …`). Each kind of value below was refused in one place and clean in another in 0.16, and is now refused in all three. With `function ft(t: <text>)`, `function fd(d: <Deal>)` (`node Deal { Name: <text> }`) `function h(flag: <boolean>, c: <crm-[:Company]->>) { return flag ? c : "x" }` and `type S = <"Seed" | "Series A">`:
  - A name bound to `null` is absent, as a written `null` is (`MOV_CALL_ARG_TYPE`, `MOV_BINDING_TYPE`, `MOV_RETURN_TYPE`). 0.16 took the name and refused only the written `null`:

    ```
    n = null
    ft(n)        # refused: null is absent, and this type may not be
    ```
  - `flag ? null : null`, and a call to a function whose every return is `null`, handed to a type that cannot be absent, are refused as a written `null` is (`MOV_CALL_ARG_TYPE`, `MOV_BINDING_TYPE`, `MOV_RETURN_TYPE`). 0.16 said nothing:

    ```
    f(flag ? null : null)   # f(s: <S>): refused
    f(nothing())            # function nothing() { return null }: refused
    ```
  - A value that may hold a record is refused in a typed variable (`MOV_BINDING_TYPE`), as an argument already was, and one that may be a record or a plain value is refused returned under a declared record type (`MOV_RETURN_TYPE`). Narrow it with `is`, or fill every arm with a value:

    ```
    x = flag ? c : "x"
    v: <text> = x   # refused: 'x' may be Company — a record, not a value
    function pick(flag: <boolean>, c: <crm-[:Company]->>): <crm-[:Company]->> { return flag ? c : "x" }   # refused
    ```
  - A call that may answer a record is refused as an argument to a value parameter written inline (`MOV_CALL_ARG_MAYBE_RECORD`), as it was held in a name:

    ```
    ft(h(flag, c))   # refused, as x = h(flag, c) then ft(x) was
    ```
  - A record literal with a key its declared type lacks is refused in a typed variable (`MOV_BINDING_TYPE`) and a `return` (`MOV_RETURN_TYPE`), as an argument already was. This is TypeScript's excess property check:

    ```
    r: <{ stage: S }> = { stage: "Seed", extra: 1 }   # refused: no key 'extra'
    ```
  - A value that may be absent is refused as an argument to a declared node type, or returned under one (`MOV_CALL_ARG_TYPE`, `MOV_RETURN_TYPE`), as a typed variable already refused it. Fill it (`?? fail("…")`), or declare `<Deal | null>`:

    ```
    d = extractOne([t], Deal)
    fd(d)        # refused: this argument may be absent
    ```
  - A node built without an `id` is refused as an argument to a record type by path that may be absent (`MOV_NODE_ARG_SHAPE`), and returned under one (`MOV_RETURN_TYPE`); it was clean. An extraction's answer handed to such a parameter is `MOV_NODE_ARG_SHAPE` where it was `MOV_CALL_ARG_TYPE`:

    ```
    g(node { Name: t })   # g(c: <crm-[:Company]-> | null>): refused, no `id`
    g(extractOne([t], Deal))
    ```
- Two forms 0.16 refused now fit: a node that fits a declared node type, in a typed variable (`w: <Deal> = node { Name: t }`), as it did as an argument; and `flag ? null : null` where `null` is allowed (`e: <text | null> = flag ? null : null`).
- Plain text given a typed parameter or returned under a declared option or date type, written or the answer of a call, is refused under the same codes, where 0.16 said `MOV_BRAND_REQUIRED`, `MOV_CALL_ARG_TYPE` or `MOV_RETURN_TYPE`.
- A written text in a write's date field stays clean. A typed variable, an argument or a `return` under `<date>` takes no written text, as in 0.16: write `Date.parse("2026-01-01") ?? …`, or pass a date.
- A written number fits only where its text is a choice (`Rating: 3` where the choices are "1", "2", "3"); one that is no choice is named as a written text is.
- Text extracted by a model is refused the same way. Declare the field's type on the node, borrowed from the field (`stage: <crm-[:Company]->.Stage> "its stage"`) or declared (`type Choice = <"Seed" | "Series A">`, then `stage: <Choice> "its stage"`). A node field with no annotation written into an option is refused at the node (`MOV_EXTRACT_NEEDS_ANNOTATION`), as one written into a date already was, and one annotated `<text>` is refused at its annotation (`MOV_EXTRACT_TYPE_CONFLICT`), naming the field's type to borrow.
- A comparison is no assignment: `c.Stage == t` and `List.includes([t], c.Stage)` stay clean.
- From 0.17.1, a list whose members may be absent no longer fits a list type whose members may not, in a typed variable, an argument and a `return` (`MOV_BINDING_TYPE`, `MOV_CALL_ARG_TYPE`, `MOV_RETURN_TYPE`). 0.17.0 took it. It fits a list type that says so, `<(number | null)[]>`, and `<json>`. Declare that type, or keep the members that are present:

  ```
  function kept() {
    scores: <number[]> = [1, null, 3]                     # refused: a member may be absent
    held: <(number | null)[]> = [1, null, 3]              # declared
    present: <number[]> = filter(held, (s) => s != null)  # kept
    return present
  }
  ```
- From 0.17.1, `type` names any type, as TypeScript's alias does: `type Score = <number | null>`, then `<Score[]>` is `<(number | null)[]>`. Written choices are also written in place on a parameter, a return and a typed variable: `s: <"Seed" | "Series A"> = …`; a node's or an extraction's field takes them by a `type`'s name only. An alias that names itself is refused (`MOV_TYPE_ALIAS_CYCLE`).
- An option the module says may hold more choices than it lists takes text, as before. So does a value the checker cannot type, a field read off a JSON value, as it does in a number or a text field. A value read from such an option is no choice: where fixed choices are taken it is plain text.
- From 0.17.3, a list of records is a type: nothing that checked is refused, and no pin moves. A function takes the records of a walk:

  ```
  type Co = <crm-[:Company]->>
  function a(cs: <crm-[:Company]->[]>) { … }
  function b(cs: <Co[]>) { … }
  function c(cs: <(Co | null)[]>) { … }
  ```
- `upgrade` rewrites nothing. Write the choices out, type the variable, or read the text as a date, by hand. The refusal holds the pin.

## 16. A field read off a date, a file or a list of them

In 0.16 `d.Year`, with `d` a date, checked clean and the checker did not know what it was. A date has no fields, so the run read nothing there. The same held for a date and time, a file, a list of any of these, and a list of lists. In 0.17 each is refused, as TypeScript refuses `d.foo` where `d` is a `Date`, and as a field read off text or a number already was.

| 0.16 | 0.17 |
|---|---|
| `d.Year` with `d: <date>` | refused (`MOV_TEXT_HAS_NO_FIELDS`): "'d' is a date, and a date has no fields". Use the date itself, or a date function: `Date.format(d, "YYYY")` |
| `born = monster.Born` then `born.Year`, or `monster.Born.Year` | refused the same way |
| `ds.Year` with `ds` a list of dates (`monster.Dates`, `map(xs, (x) => x.Born)`) | refused the same way: "'ds' is a list of dates" |
| `d?.Year`, `d.Year == null` | refused the same way: `?.` reads past an absent value, not past one with no fields |
| `tags.x` with `tags = monster-[:Lair]->.Tags`, a list field read over many: a list of lists of text | refused (`MOV_TEXT_HAS_NO_FIELDS`) |
| `p.a.x` with `p: <{ a: text }>`, and `by.key?.x` with `by` a map of text | refused (`MOV_TEXT_HAS_NO_FIELDS`): a member's value is read as a name's is |
| `monster-[:Lair]->.Title`, `posts.Title` with `posts` a list of records | clean: a field read across records |
| `j.x` with `j` a JSON value, or a value the checker cannot type | clean, as before |

- Every such read draws the code a field read off text already drew, `MOV_TEXT_HAS_NO_FIELDS`: off a date, a date and time and a file as off text, a number and a true/false value.
- A list has the fields its members have. A list of records reads each record's field, and a list of values has none.
- Two reads changed their code. `monster.Born.Year`, read through a date field, and `x.Tags.foo`, read through a list field, drew `MOV_READ_THROUGH_FIELD`, whose message said to name the field first. Both now draw `MOV_TEXT_HAS_NO_FIELDS`: each is refused for what the field holds, and the message says to use the value itself.
- `upgrade` rewrites nothing. The read never gave a value, so write what the program means by hand. The refusal holds the pin.

## 17. The record before a write holds one record or none

In 0.16 the record before a write (`company-[:@old]->`) was read as a walk over many: `first(company-[:@old]->)` picked it. In 0.17 it holds one record or none, as an edge a module declares so (section 5): none where the write created the record, the record as it stood where the write found or updated it. A walk off a write's handle, or a match's, is counted by its edges, as a walk off any record is.

| 0.16 | 0.17 |
|---|---|
| `was = first(company-[:@old]->)` | `was = company-[:@old]->`; `first(…)` and `only(…)` around it stay clean and change nothing |
| `company-[:@old]->.Stage` | refused (`MOV_ABSENT_REQUIRED`): `company-[:@old]->?.Stage`, absent where the write created the record |
| `count(company-[:@old]->)`, `exists(company-[:@old]->)` | unchanged: 0 or 1, false or true |
| `map(company-[:@old]->, …)` | refused (`MOV_COLLECTION_OP_NOT_A_COLLECTION`): read the record as it is, or write a block, `company-[o:@old]-> { … }`, which runs once or not at all |
| `was[0]`, with `was = company-[:@old]->` | refused (`MOV_AT_RECORD_KEY`): write `was`. A pick by position off one record has no position to pick: the record before a write holds one record or none, not a list |
| `prev = first(org-[:@old]->)`, then `first(prev-[:@old]->)` | `org-[:@old]->-[:@old]->` |
| `h-[:Site]->.Title` off a write's handle, where `Site` holds exactly one | the title, as in 0.16 where the read found one record (it gave one value for one record and a list for several); over an edge that holds one or none, `h-[:Spot]->?.Title` |

- `upgrade` rewrites none of these, `?.` included: write the 0.17 form by hand, and the refusal holds the pin. A read off a name that holds the record (`was.Stage`) is the one exception: it gets `?.` unasked, as a read off any name that may be absent does (section 10).
- `company-[:@old]->?.Stage` answers what `company-[:@old]->.Stage` answered in 0.16: the value, or nothing.
- A typed variable holds the old record when its type says it may be absent: `was: <crm-[:Companies]-> | null> = company-[:@old]->`.
- A walk off a handle whose type the catalog does not describe (a type known only by what is written to it) still holds many.
- The record before a write crosses no wire: the engine answers it from the handle, and a parked run saves it as before.

## 18. A whole program

A morning digest of GitHub notifications, written for 0.17. The pull request and the issue each may be missing, so each is read with `?.`, and the list of lines is joined, never written into text on its own:

```
gh   = connect `@lf/github` using my_github
chat = connect `@lf/slack` using my_slack

function triage(t: <cron-[:Ticks]->>) {
  lines = gh-[n:Notifications WHERE n.Reason IN ["review_requested", "mention"] ORDER BY n.`Updated At` DESC]-> {
    url = coalesce(n-[:`Pull Request`]->?.`HTML URL`, n-[:Issue]->?.`HTML URL`, "")
    return "• ${n.Title} (${n.Reason}) ${url}"
  }
  if (count(lines) == 0) { return "nothing needs you" }
  channel = only(chat-[ch:Channels WHERE ch.Name == "general"]->)
  if (channel == null) { fail("no #general channel") }
  write channel-[:Messages]-> { Message: "GitHub needs you:\n${Text.join(lines, "\n")}" }
}

listen to cron-[t:Ticks WHERE t.Schedule == "30 8 * * 1-5"]-> fire triage
```

## 19. Diagnostic code index

Codes keep their names across releases; only their texts change.

| code | what 0.17 reports |
|---|---|
| `MOV_V5_HIDES_BUILTIN` | a name called `fire` or by another statement word |
| `MOV_V5_SPELLING` | a retired function name, `ai(…)`, an old spelling in a head, `CONTAINS`, an `IN` inside brackets other than a field of the record against a list |
| `MOV_HOP_FILTER_UNSUPPORTED` | a membership test over an unbounded source, on a list field whose module declares no `contains`, or on a list that is no field of the record |
| `MOV_HOP_FILTER_RESIDUAL` | the same test, as a warning, where another test narrows the walk |
| `MOV_ENUM_UNKNOWN_VALUE` | a written text or number that is no choice of the option it is written into, given to or returned as, in a conditional, a fallback or a list as alone; an option holding a choice the declared type lacks; a list compared with a text that is no option of its field |
| `MOV_ENUM_PLAIN_TEXT` | plain text, or an option that may hold more choices than it lists, written where an option with fixed choices is taken |
| `MOV_BINDING_TYPE` | a value that does not fit its variable's declared type (`s: <T> = …`) |
| `MOV_TYPE_ALIAS_CYCLE` | a `type` that names itself, directly or through other types (0.17.1) |
| `MOV_TYPE_ALIAS_CHAIN_TOO_LONG` | a `type` whose chain of aliases (`type A = <B>`, `type B = <C>`, …) passes through more than 16 (0.17.1) |
| `MOV_TYPE_NOT_AT_FILE_LEVEL` | a `type` written inside a function, which the engine does not run; move it to the top of the file (0.17.1) |
| `MOV_WRITE_REFUSAL_UNDECLARED` | a write's `else (why) { … }` on a record type that declares no refusal, or on a write the checker cannot type (0.17.1) |
| `MOV_WRITE_REFUSAL_IN_CALL` | a write with a handler written inside a call's arguments; bind the write first (0.17.1) |
| `MOV_WRITE_REFUSAL_TYPE_UNKNOWN` | a write's handler where the record may be one of several types (0.17.1) |
| `MOV_DATE_PLAIN_TEXT` | plain text written where a date is taken |
| `MOV_EXTRACT_TYPE_CONFLICT` | an extracted field annotated `<text>` and written where an option with fixed choices is taken |
| `MOV_BUILTIN_ARG_TYPE` | a function handed the wrong type, or a value the checker cannot type |
| `MOV_TEXT_PART_LIST` | a list written into text |
| `MOV_FOLD_NEEDS_ORDER` | a join, `first`, `List.last`, `xs[0]` or `reduce` over a walk read in no particular order |
| `MOV_LIST_SPREAD_NOT_A_LIST` | `...` of one value |
| `MOV_WRITE_FIELD_TYPE` | a list written into a field that holds one value; a number, a boolean, a date or a date and time written into an option |
| `MOV_COMPARE_TYPE_MISMATCH` | a list compared with one value |
| `MOV_LIST_NEVER_ABSENT` | a fallback, a null test (`exists(xs)` included) or a condition on a list |
| `MOV_TEXT_HAS_NO_FIELDS` | a field read off a list of texts or numbers (`xs.Title`, `xs.Title == null`), as off one text, a list of lists of them, and a member of a record or a map that holds one; a field read off a date, a date and time or a file, or off a list of them |
| `MOV_BRAND_REQUIRED` | plain text returned under a declared return type that asks for a brand (it was `MOV_RETURN_TYPE`), as a typed variable and an argument already said |
| `MOV_AT_RECORD_KEY` | a key, or a position (`was[0]`), looked up off one record |
| `MOV_COLLECTION_OP_NOT_A_COLLECTION` | `map(…)` or `filter(…)` of the record before a write (`company-[:@old]->`) |
| `MOV_ABSENT_REQUIRED` | a read through a record or an edge that may be absent (`x?.F` included, where a value is needed), or `null` into a required field |
| `MOV_FUNCTION_UNKNOWN` | a method call, or a field's function used outside its field (a closure's body in that field's value included) |
| `MOV_EXPR_PARSE` | `?.` two fields deep |
| `MOVENG_RUNTIME` | a module answered a count its edge does not declare |
| `MOVENG_LANGUAGE_VERSION` | a run parked under a 0.16 pin, resumed |
