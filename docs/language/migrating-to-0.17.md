# Migrating to 0.17

0.17.0 opens a new compatibility key: it reads pins of `0.17.x` only. A project pinned to `0.16.x` is refused by name until it is upgraded, and keeps running on a 0.16 engine until then. `listen-fire upgrade` moves the pin once every file checks clean.

Three ideas run through the release:

- **A built in function is named for the type it works on.** `Number.sum` adds numbers and `Date.earliest` compares dates. No function does something different for each type it is handed.
- **An edge says how many records it holds.** A module declares it, and the checker types a read by it: a list over many, a value that may be absent over one or none, a plain value over exactly one.
- **A list is a list.** It is never absent, it is not one value, and it is not written into text.

## Contents

- [1. How the pin moves](#1-how-the-pin-moves)
- [2. `fire` is a reserved word](#2-fire-is-a-reserved-word)
- [3. The standard library's names](#3-the-standard-librarys-names)
- [4. `ai(…)` is removed](#4-ai-is-removed)
- [5. How many records an edge holds](#5-how-many-records-an-edge-holds)
- [6. A read over many is always a list](#6-a-read-over-many-is-always-a-list)
- [7. A list where one value is taken](#7-a-list-where-one-value-is-taken)
- [8. A list is never absent](#8-a-list-is-never-absent)
- [9. A list written into text](#9-a-list-written-into-text)
- [10. No methods, and guarding what may be absent](#10-no-methods-and-guarding-what-may-be-absent)
- [11. A function a field offers](#11-a-function-a-field-offers)
- [12. Smaller changes](#12-smaller-changes)
- [13. For module authors](#13-for-module-authors)
- [14. For hosts](#14-for-hosts)
- [15. A whole program](#15-a-whole-program)
- [16. Diagnostic code index](#16-diagnostic-code-index)

## 1. How the pin moves

- `listen-fire upgrade` checks every movement file as a move up from its pin. It applies the rewrites that keep a program's meaning unasked. It applies the others only with `--all`, and says why each one needs you to look. It leaves alone what has no rewrite.
- The pin (`engine:` in `lf.yaml`) moves to `0.17.0` only when no file has an error. Nothing is moved by an ordinary edit.
- A run that is waiting when you upgrade keeps the pin it parked under, and 0.17 refuses to resume it by name (`MOVENG_LANGUAGE_VERSION`). Let waiting runs finish on 0.16 before you move the project.
- Each section below says what `upgrade` does for its change.

## 2. `fire` is a reserved word

In 0.16 `fire` was a name like any other. In 0.17 it starts a new run (`fire Name(arguments)`), so no binding, parameter, alias, import or function is called `fire`.

| 0.16 | 0.17 |
|---|---|
| `function intake(fire: <w-[:Monster]->>) {` | refused (`MOV_V5_HIDES_BUILTIN`, suggesting `fired`) |
| `function intake(fired: <w-[:Monster]->>) {` | clean |

- A field, a record's key, an edge or a string called `fire` stays as it is.
- `upgrade` renames nothing. Rename the declaration and every read of it by hand. The refusal holds the pin.
- The statement itself is new: `fire review(monster)` starts a new run of the top level function `review` on the text the project holds now, and the firing run carries on. Why it exists is in [the CHANGELOG](../../CHANGELOG.md) and the handbook's chapter on handing off to a new run.

## 3. The standard library's names

In 0.16 `List.min(xs)` over dates checked clean and answered absent every time. In 0.17 each function is named for the type it works on, and the old name is refused with its rewrite.

| 0.16 | 0.17 | `upgrade` |
|---|---|---|
| `List.sum`, `List.avg`, `List.min`, `List.max` over numbers | `Number.sum`, `Number.average`, `Number.smallest`, `Number.largest` | unasked |
| `List.min`, `List.max` over dates, or over date and times | `Date.earliest`, `Date.latest`, `DateTime.earliest`, `DateTime.latest` | `--all` (the old call always answered absent) |
| `List.sum`, `List.avg` over text or over members of unknown type; `List.min`, `List.max` over text | none: the message gives the remedy (sort and take the first, for text) | never |
| `Number.round(x, 2)` | `Number.toPrecision(x, 2)` (`Number.round(x)` is whole numbers only) | `--all` (the old call ignored the 2) |
| `Text.length(list)` | `count(list)` | unasked; inside a walk's brackets `--all` |
| `sort(xs, key, direction)` | `Number.sort`, `Text.sort`, `Date.sort` or `DateTime.sort`, named for the key's type | unasked for numbers, text and dates; `DateTime.sort` with `--all`; never where the key's type is unknown |
| `Text.from(x)` of a number, a boolean, a date | `Number.toText(x)`, `Boolean.toText(x)`, `Date.format(x, "YYYY-MM-DD")`; text stays `x` | unasked |
| `Text.from(x)` of a date and time | `DateTime.toIso(x)` (writes it in UTC) | `--all` |
| `Date.from(x)` of text | `DateTime.toDate(DateTime.parse(x))`, or `Date.parse(x)` where the text holds only a date | unasked |
| `DateTime.from(x)` of text | `DateTime.parse(x)` | unasked |
| `DateTime.from(x)` of a date | `DateTime.at(x, "00:00", "UTC")` | `--all` (the old call answered absent for a date field with no readable date; `DateTime.at` fails the run) |
| `Date.from(x)` or `DateTime.from(x)` of a value of unknown type | the same `parse` calls | `--all` (a number at run time was read as milliseconds) |
| `Date.from(x)` or `DateTime.from(x)` of a number or a boolean | none: no number is read as a date | never |
| `Number.parse(x)` of a number | `x` | `--all` |
| `Text.concat`, `fail`, `File.from` given a number, boolean or date | the argument written as in the `Text.from` rows | as the row for its type |
| `Text.join(xs, s)` over numbers, booleans or dates | `Text.join(map(xs, (x) => Number.toText(x)), s)` | unasked where the list is a name or a `map`; `--all` over date and times; a list read straight off a walk is left to you, with the rewrite in the message |
| `Date.addDays`, `Date.daysBetween`, `Date.format`, `DateTime.toIso` given text | the argument wrapped in `Date.parse` or `DateTime.parse` | unasked |
| `Date.format(x, p)` of a date and time | `DateTime.format(x, p)` | unasked |

- `Date.sort` and the date rewrites assume a module's date is ten characters of ISO text, as its contract says. A module that hands back anything else now sorts it last, where 0.16 sorted it as text.
- `Number.sum` of an empty list is `0`. `Number.average`, `smallest`, `largest`, `earliest` and `latest` answer absent for an empty list, so a rewritten program can gain a new absent value to handle, and hold its pin until you do.
- Interpolation is unchanged: `"${n}"` writes any plain value, as before. A list is the exception (section 9).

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
| many (the default) | a list of `F` | for one or none edges |
| one or none | refused (`MOV_ABSENT_REQUIRED`) | `F`, or absent |
| exactly one | `F` | `F` |

| 0.16 | 0.17 | `upgrade` |
|---|---|---|
| `"From ${monster-[:Home]->.Title}"` over an edge that holds one or none | `"From ${monster-[:Home]->?.Title}"` | unasked |
| `"From ${monster-[:Lair]->.Title}"` over an edge that holds many | refused (`MOV_TEXT_PART_LIST`); write `"${only(monster-[:Lair]->)?.Title}"`, which fails the run where the edge holds more than one | `--all` |
| `"${only(monster-[:Home]->)?.Title}"` | still clean | left as written |
| `"${monster-[:Den]->.Title}"` over an edge that holds exactly one | clean | |

- `only(…)`, `first(…)` and `last(…)` around a walk stay accepted and change nothing for an edge that holds one or none.
- A walk of several hops holds many if any hop holds many. Otherwise it may be empty if any hop may be empty.
- A `WHERE` or a `LIMIT` in the brackets of an exactly one edge makes it one or none. A backwards hop holds many.
- `?.` reads one field. `monster-[:Home]->?.Title.Foo` does not parse (`MOV_EXPR_PARSE`): name the record, test it, then read the fields (`h = monster-[:Home]->`, then `h?.Title`).
- A name bound to an edge that may be empty must be tested before it is read through, whatever bound it (`MOV_ABSENT_REQUIRED`): `h = monster-[:Home]->` then `h.Title` is refused, and `h?.Title` is clean.
- A module's count that is wrong now fails the run, not the check (section 13).

## 6. A read over many is always a list

In 0.16 a field read over an edge that holds many gave one value for one record, a list for several, and nothing for none. In 0.17 it is a list in every case, `[]` for none and `["a"]` for one. A program that still checks clean under both can run differently:

- `List.includes(monster-[:Lair]->.Title, "a")` over one record answers right. In 0.16 it was handed one text and answered false.
- `map(monster-[:Lair]->.Title, …)` over none or one record runs. It failed the run in 0.16.
- Written into a list field, a read over none writes `[]` (it wrote nothing before). Written into a field that takes any data, it writes a list for none and for one.
- A field of a record held in a field, read off a walk (`monster-[:Lair]->.Extra.Owner`), runs, one value for each record. In 0.16 the engine refused it at run time.
- `count(monster-[:Lair]->.Counts)`, where `Counts` is a list field, counts the lairs: it is a list of lists, one for each lair.
- Three more reads give `[x]` and `[]` where they gave `x` and nothing: a field read off the record before a write (`h-[:@old]->.F`), an extraction's hop read, and a field read off a block's returned records (`xs.F`).

## 7. A list where one value is taken

A list is not one value. In 0.16 these checked clean and compared or wrote the list's members one by one, or wrote nothing. In 0.17 each is refused.

| 0.16 | 0.17 | `upgrade` |
|---|---|---|
| `Title: monster-[:Lair]->.Title` into a text field | refused (`MOV_WRITE_FIELD_TYPE`): read one record with `only(…)?.Title`, or join the list | `--all`, where the read fits the place (a required field cannot take an absent value, so you choose) |
| `monster.Tags == "lead"` | refused (`MOV_COMPARE_TYPE_MISMATCH`): `List.includes(monster.Tags, "lead")` | `--all` (the old test compared each member; a comparison with one value does not) |
| `"lead" IN monster.Tags` outside a walk's brackets | `List.includes(monster.Tags, "lead")` (`MOV_V5_SPELLING`) | unasked |

- Membership is `"lead" IN c.Categories` inside a walk's brackets, and `List.includes(c.Categories, "lead")` outside them.
- A list compared with a text that is no option of its field is refused for the unknown option (`MOV_ENUM_UNKNOWN_VALUE`), as any unknown option is.

## 8. A list is never absent

An empty list is not absent. In 0.16 `walk.F ?? "none"` took the fallback for no record. In 0.17 the list is `[]`, so the fallback is never taken, and the checker refuses the line (`MOV_LIST_NEVER_ABSENT`).

| 0.16 | 0.17 |
|---|---|
| `coalesce(monster-[:Lair]->.Title, ["none"])` | refused: a fallback after a list is never taken |
| `monster-[:Lair]->.Title == null` | refused: always false |
| `monster-[:Lair]->.Title ? "a" : "b"` | refused: a list is always true, even empty |
| `count(monster-[:Lair]->.Title) == 0 ? "none" : "some"` | clean: ask whether it is empty by counting |

- Use `count(xs) == 0` and `count(xs) > 0`. The same holds for `Text.split(…)` and a list written in place.
- A list field of a record that may be absent (`text[] | null`) keeps its old behaviour.
- `upgrade` offers no rewrite: the meaning differs, so the author chooses.

## 9. A list written into text

In 0.16 `"${xs}"` wrote a list's members with commas and no space, and `Text.concat` did the same. In 0.17 a list is refused in text (`MOV_TEXT_PART_LIST`).

| 0.16 | 0.17 | `upgrade` |
|---|---|---|
| `"tags: ${Text.split(monster.Name, ",")}"` | `"tags: ${Text.join(Text.split(monster.Name, ","), ",")}"` | unasked for a list of text |
| `Text.concat("a", monster.Tags)` | `Text.concat("a", Text.join(monster.Tags, ","))` | the author chooses |
| `"${monster-[:Lair]->.Title}"` | `Text.join(…)` once the walk is ordered, or `only(monster-[:Lair]->)?.Title` where it holds one | `--all` writes the `only(…)` form |

- A walk read in no particular order cannot be joined (`MOV_FOLD_NEEDS_ORDER`): add `ORDER BY l.Title` on the hop.

## 10. No methods, and guarding what may be absent

| 0.16 | 0.17 |
|---|---|
| `monster.Name.lower()` | refused (`MOV_FUNCTION_UNKNOWN`): `Text.lower(monster.Name)` |
| `x = monster-[:Home]->` then `x.Title` | refused (`MOV_ABSENT_REQUIRED`): `x?.Title`, or test `x` first |
| `Title: null` into a required field | refused (`MOV_ABSENT_REQUIRED`): write a value that is there |

- A call after a dot, on a record or a walk, is refused wherever it stands, a write's field value included. Call the function by name with the value as its first argument. The message writes the call when exactly one function fits.
- A record that may be absent is guarded whatever bound it: a name, a function's answer, a conditional (`flag ? only(w) : null`).
- `Kind: null` into a field that is not required is clean.

## 11. A function a field offers

A module's field may offer functions as its value. Slack's message text offers `SLACK_MESSAGE`, which writes a message in the shape Slack asks for.

| 0.16 | 0.17 |
|---|---|
| `x = SHOUT("a", monster.Name)` | refused (`MOV_FUNCTION_UNKNOWN`), naming the field that offers it |
| `Title: SHOUT("say hi to", monster.Name)` | clean, as in 0.16: a field's function, by its plain name, as that field's value |

- In 0.16 the first line checked clean and failed the run.
- A catalog built before 0.17 carries no offered functions, so the call is refused until the host rebuilds it (section 14).

## 12. Smaller changes

- **An old spelling in a listen, await or block head is refused like anywhere else.** `listen to w-[m:Monster WHERE LOWER(m.Name) == "dragon"]->` is refused (`MOV_V5_SPELLING`) and written `Text.lower`. `upgrade` rewrites it: the safe spellings unasked, the rest with `--all`.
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

- **The engine now fails the run when the module answers otherwise.** In 0.16 the count was never checked. The failure reads, for an edge that holds one or none that answered two:
  - `'Monster-[:Home]->' answered 2 records for the Monster 'm1' in module 'world', and the module declares the edge holds one record or none. The module's declaration or its data is wrong: a walk over this edge cannot be read as many.`
- For an edge declared exactly one that answered none: `… answered no record for the Monster 'm1' …, and the module declares the edge holds exactly one record. The module declares the edge is never empty, so its declaration or its data is wrong.`
- Declare `neverEmpty` only where the vendor guarantees the record. Never derive it from `required`: `required` is a rule about writing, and a record saved before the rule has none.
- `neverEmpty` beside `cardinality: 'many'` is refused when the module is described, saying why.
- A module that reads a vendor's history answers only the current value on an edge that holds one. Attio's reference attributes skip a value marked no longer active.
- A module that pushes `==` on a list field to its vendor must push `"x" IN field` the same way. The engine sends it as op `in` with the literal on the left.
- A field's `functions` (section 11) reach the checker; a module need do nothing more than list them.
- Where an edge's count depends on data that arrives whole, refuse a delivery that breaks it at the door, as Stripe does for a delivery whose object is not the kind its event names.

## 14. For hosts

- The catalog carries two more optional members, so the catalog snapshot stays version 3: `holds` on an edge (`"one"` or `"oneOrZero"`; absent means many) and `fieldFunctions` on a writable root (the names each field offers). See [the snapshot](../contracts/catalog-snapshot.md).
- **A host that sends neither gets every edge as many, and every field function refused by the check.** A program that reads `m-[:E]->.Name` in text then checks clean under `listen-fire` and is refused on that host. Pass the counts through.
- A host that runs the engine reads the engine's count failures (`MOVENG_RUNTIME`, section 13) as it reads any run failure.
- A run parked under a 0.16 pin is refused by name on resume (section 1).

## 15. A whole program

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

## 16. Diagnostic code index

Codes keep their names across releases; only their texts change.

| code | what 0.17 reports |
|---|---|
| `MOV_V5_HIDES_BUILTIN` | a name called `fire` |
| `MOV_V5_SPELLING` | a retired function name, `ai(…)`, an old spelling in a head, `IN` outside brackets |
| `MOV_BUILTIN_ARG_TYPE` | a function handed the wrong type, or a value the checker cannot type |
| `MOV_TEXT_PART_LIST` | a list written into text |
| `MOV_FOLD_NEEDS_ORDER` | a join, `first` or `reduce` over a walk read in no particular order |
| `MOV_WRITE_FIELD_TYPE` | a list written into a field that holds one value |
| `MOV_COMPARE_TYPE_MISMATCH` | a list compared with one value |
| `MOV_LIST_NEVER_ABSENT` | a fallback, a null test or a condition on a list |
| `MOV_ABSENT_REQUIRED` | a read through a record or an edge that may be absent, or `null` into a required field |
| `MOV_FUNCTION_UNKNOWN` | a method call, or a field's function used outside its field |
| `MOV_EXPR_PARSE` | `?.` two fields deep |
| `MOVENG_RUNTIME` | a module answered a count its edge does not declare |
| `MOVENG_LANGUAGE_VERSION` | a run parked under a 0.16 pin, resumed |
