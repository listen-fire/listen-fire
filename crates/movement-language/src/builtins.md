## Builtins — every function and helper family, one entry each

Every built-in function, one section each — fetch one by name (`builtins#Number.sum`) instead of the whole chapter. Each entry gives the signature, what it means, whether the result is always there or `T | absent`, an ordering requirement where one exists, and an example. The reference chapter's *operators-and-functions* is the one-page version of this list. Entries run in groups: the core words, then each namespace with its members. Core words are always there and never qualified; a namespace member is always written with its namespace (`Text.upper(x)`). Every argument is checked when you save, and a call is typed by what it gives back (`Text.upper(x)` is text), so a built-in's call written into a number field is refused. A call can sit inside any expression and runs left to right.

Inside walk brackets `-[…]->` a function is spelled as it is outside them, as in `ch-[m:Messages WHERE Text.includes(Text.lower(m.Text), "urgent")]->`; only the logic words keep their capitals there (`AND`, `OR`, `NOT`). Each section is headed by the name you write (`Text.upper`, `Number.sum`), which is what you fetch it by.

## Core words

### x == null

`x == null` → `boolean`, always present — the presence test inverted (`x != null` is true when there is a value). Takes a bound name or a field read off one (`x.`Field` == null`), and proving a field absent proves nothing about the record it came off — proving it *present* (`!= null`) is what narrows the record.

```
if (`Suggested Action` == null) { fail("nothing to act on") }
```

### exists

`exists(walk)` → `boolean`, always present — whether a relationship has any records. Takes a walk only, with an optional `WHERE` through an alias (`exists(m-[a:Attachments WHERE Text.includes(a.Name, "pdf")]->)`); on a value it is refused with the `!= null` rewrite. `!exists(…)` is has-none. `if (x != null) { … }` narrows `x` present *inside that arm only*; `x != null ? a : b` narrows the same way inside `a`.

```
if (exists(msg-[:Attachments]->)) { … }
```

### count

`count(list | walk)` → `number`, always present, reads any order. The member count; `0` for null.

```
n = count(co-[t:Team]->)
```

### only

`only(list | walk)` → `T | absent`, reads any order — *the one that matched*: answers that record or value, and fails the run if there turns out to be more than one. Reach for it whenever a `WHERE` narrows to a single thing; over a bare walk it binds the whole record.

```
channel = only(chat-[ch:Channels WHERE ch.Name == "ops"]->)
```

### first

`first(list)` → `T | absent` — needs an ordered sequence: a walk answers a set, in no order, so put an `ORDER BY` on the hop or sort it by its type (`Text.sort`, `Number.sort`). Refused otherwise (the message points at `only` when the source is really a single-match lookup).

```
newest = first(crm-[c:Companies ORDER BY c.`Created At` DESC]->.Name)
```

### map

`map(list, f)` or `map(list, f, settings)` → a list of what `f` returned, member by member, in the order given — always present (each slot may itself be absent when `f`'s value is). `f` is a function `(member) => { … }` or `(member) => expression` and takes its parameter's type from the collection; it is handed no position, so a function written in place with a second parameter is refused (each member with its position is `List.indexMap`). It may `await` (each member waits on its own). `map` alone among the five may skip `return` — each slot is then absent and the closure's writes still run — and a bare `map(...)` with no binding is a legal statement on its own.

```
bulleted = map(lines, (t) => { return "• ${t}" })
upper    = map(lines, (t) => Text.upper(t))
map(ch-[m:Messages]->, (m) => { write graph-[:note]-> { text: m.Text } })
```

`settings` is a record written in place, last: `onError` (`"error"`, the default, `"warn"` or `"ignore"`: what a member whose function fails does — the other two leave it out of the answer, `"warn"` with a warning on the trace), `concurrency` (members run at once) and `initialConcurrency` (a first batch of that size runs to the end before the rest start, so a prompt cache is warm before the fan-out). The answer stays in input order, and members writing the same `unique by` key take turns, so the record is made once. See *map-and-filter-settings* in the expressions chapter.

### filter

`filter(list, f)` or `filter(list, f, settings)` → the members `f` answered `true` for, in order, always present. `f` must give a boolean — `return` one, or write the condition as the body. `settings` is the same record `map` takes; a member whose predicate fails is not kept. A test that keeps only members that are there (`(x) => x != null`) answers a list of present members.

```
kept = filter(lines, (t) => { return Text.length(t) > 0 })
```

### reduce

`reduce(list, f, start)` → whatever `f` last returned, always present when `start` is. With no start, `reduce(list, f)` starts from the first member, and `[]` is absent. Needs an ordered list: a walk answers a set, in no order, so sort it by its type (`Number.sort`, `Text.sort`) or put an `ORDER BY` on the hop. `f` is `(carried, member) => { … }` and must `return` the next carried value.

```
total = reduce(lines, (carried, t) => { return carried + Text.length(t) }, 0)
```

### members

`members(<T>)` → a list of a **closed** type's values, always present, in the order they were **declared** — a refinement you wrote, or a field's option set borrowed from a system. Refused on a field whose values are merely *known* (other values are legal there too), since that has no complete membership.

```
theses = members(<Thesis>)
```

## Operators and indexing

### conditional

`c ? a : b` — the value-level conditional; `if (c) { … }` branches statements instead. The `: b` is required, so a conditional always has a type. Only the arm that is taken is evaluated, so a call in the other arm never runs. The condition guards its own `a` the way a statement `if` guards its arm, so a presence test on the condition narrows inside `a` only.

```
line = domain != null ? "${domain}" : ""
```

### a ?? b

`a ?? b` → `a` when it has a value, else `b`, as in TypeScript (an empty text is a value). Present whenever one side is unconditionally present (a literal, or anything already known to be there); `a ?? b ?? c` takes the first with a value. It stops at the first side that has one, so a later side that calls a model, reads a file or fails the run does nothing when an earlier one is present. It is typed as either side: `n ?? "n/a"` is a number or a text. Beside `||` or `&&` it needs parentheses, as in TypeScript: `(a ?? b) || c`.

```
Name: msg.`Sender Username` ?? msg.`Sender First Name` ?? "unknown"
```

### unary minus

`-x` → `number` — arithmetic negation. The operand must already be a number that is there: coerce first if it isn't (`-(Number.parse(x) ?? 0)`), and narrow one that may be absent or give it a fallback with `??`. Parenthesise a sub-expression the same as any arithmetic: `-(a + b)`.

```
delta = -(after - before)
```

### remainder

`a % b` → `number` — same precedence as `*` and `/`, left-associative. TypeScript semantics: the sign follows the dividend (`-7 % 20` is `-7`, not `13`). Both operands must already be numbers that are there (narrow one that may be absent, or give it a fallback with `??`), the same rule every arithmetic operator has; division by zero answers `null`.

```
leftover = amount % batch_size
```

### xs[i]

Indexing, by what you index. `xs[n]` → `T | absent` — a number index into a list, needing an ordered sequence exactly as `first` does (refused otherwise). A list literal is a tuple, so `[a, b][0]` reads the first slot exactly and is always present. `d.k` → present when `k` is one of the dict's own written keys (a typo is refused with a did-you-mean). `d[key]` → `T | absent` when the key is computed at run time, or when the dict's per-key shape isn't known (a system value, a `List.groupBy`/`List.keyBy` result — its keys are data, not declarations).

```
top    = Text.sort(names)[0]
copy   = { intro: "Welcome", body: "…" }
bucket = copy.intro
```

## Text

### Text.trim

`Text.trim(text)` → `text`, and `text | absent` when `text` may be absent (null in, null out) — the text with leading and trailing whitespace removed.

```
name = Text.trim(msg.Subject)
```

### Text.lower

`Text.lower(text)` → `text`, and `text | absent` when `text` may be absent (null in, null out) — the text, lowercased.

```
key = Text.lower(msg.From)
```

### Text.upper

`Text.upper(text)` → `text`, and `text | absent` when `text` may be absent (null in, null out) — the text, uppercased.

```
code = Text.upper(Text.trim(msg.Subject))
```

### Text.includes

`Text.includes(text, part)` → `boolean` — whether the text contains `part`. Letter case counts, as in JavaScript's `includes`; to ignore it, lower both sides. Written the same way inside a walk's brackets.

```
urgent = Text.includes(Text.lower(msg.Subject), "urgent")
```

### Text.length

`Text.length(text)` → `number`, always present — the characters of a text as a person sees them: a flag, an emoji and an accented letter are each one. `0` for null. A list's length is `count(xs)`.

```
big = Text.length(msg.Body) > 500
```

### Text.split

`Text.split(text, separator?)` → a list of text, always present (empty when the text is empty). Each piece is trimmed and empty pieces are dropped; `separator` defaults to `","`.

```
tags = Text.split(msg.Subject, ";")
```

### Text.concat

`Text.concat(a, b, …)` → `text`, always present — joins its arguments, each of them text. An argument that may be absent is accepted and adds nothing. Any other value is written as text first, by its own type's function: `Text.concat("Total: ", Number.toText(n))`. A list is refused, as it is in an interpolated text: join it first, `Text.concat("Tags: ", Text.join(tags, ", "))`. A value the checker cannot type (a model's answer) is refused: write it with interpolation, `Text.concat("Total: ", "${x}")`.

```
line = Text.concat(msg.From, " — ", msg.Subject)
```

### Text.join

`Text.join(list, separator)` → `text`, always present — joins a list of text, an absent member skipped. A list of other values is written as text first: `Text.join(map(xs, (x) => Number.toText(x)), ", ")`. The separator is text written in place (`", "`), never a name or a template. Needs an ordered sequence: a walk answers a set, in no order, so put an `ORDER BY` on the hop or sort it (`Text.sort`; a relationship the source keeps in order needs neither); refused otherwise naming the fix. Over a bound block it joins what the iterations returned. It is how a list is written into text: interpolation refuses a list (`"Tags: ${tags}"`), and takes its join, `"Tags: ${Text.join(tags, ", ")}"`. A walk read for a field is a list too, one value for each record it lands on, written in place or through a name bound to the walk or to the read: ordered, it is joined; where the edge holds one record (a task's owner), read the field off that one, `"${only(task-[:Owner]->)?.Name}"`, which fails the run where there are more.

```
roster = Text.join(Text.sort(co-[t:Team]->.Name), ", ")
```

### Text.chunks

`Text.chunks(text, { size | entities, overlap })` → a list of text, always present — cuts a long text into pieces. `size` bounds each piece by characters; `entities` instead sizes each piece by the records it is expected to yield, cutting on whole lines; exactly one of the two is written, and `overlap` (characters repeated from the piece before) works with either. `unit:` takes only `"chars"`.

```
pieces = Text.chunks(text, { size: 40000, overlap: 2000 })
```

### Text.regexExtract

`Text.regexExtract(text, pattern, group?)` → `text | absent`, absent when nothing matches — the first regex match, or the first capture group when the pattern has one. The pattern reads whole characters (`.` matches an emoji) and is absent when malformed: escape only punctuation (`\\.`, `\\-`) or a known escape (`\\d`, `\\s`, `\\x41`, `\\u{1F600}`); an octal escape or an unknown letter escape is malformed.

```
ref = Text.regexExtract(m.Subject, "(DEAL-\\d+)")
```

### Text.slug

`Text.slug(text)` → `text`, and `text | absent` when `text` may be absent — a lowercase-hyphen slug.

```
slug = Text.slug("Acme Corp Ltd.")   # "acme-corp-ltd"
```

### Text.pairs

`Text.pairs(record, separator?)` → `text`, and `text | absent` when `record` may be absent — a record or a dict rendered as `key=value` pairs, keys in the order they were written (a dict literal's own order; a declared or extracted record's field order), joined by `separator` (default `" | "`). It takes a record from a walk or a name — `Text.pairs(e)` inside `deduped-[e:entries]-> { … }`, an extracted node, a `first(…)` answer — as well as a literal. Each value renders exactly as `${…}` interpolation would: absent is empty, a boolean is `true`/`false`, a number is `Number.toText`'s form. A nested node or edge field is SKIPPED, not stringified — only scalar fields make it into the line. Refused on `<json>`: it looks keyed but the checker cannot see its keys, so name the fields into a dict first.

Project A's composer posts one Slack line per candidate row:

```
summary = Text.pairs({ name: c.Name, url: c.Website, stage: c.Stage })
# "name=Acme | url=acme.com | stage=Series A"
```
```
line = "candidate — ${Text.pairs({ name: c.Name, url: c.Website }, ", ")}"
# "candidate — name=Acme, url=acme.com"
```

### Text.sort

`Text.sort(list of text)` / `Text.sort(list, { order: "desc" })` / `Text.sort(list, (r) => r.name)` / `Text.sort(list, (r) => r.name, { order: "desc" })` → the same members in order, always present (reads any order in, answers an ordered list). Text is compared by code point, with no locale: upper case letters come before lower case ones (`"Zoe"` before `"adam"`), and a number member is compared as its text (`"10"` before `"9"`); rank numbers with `Number.sort`. An absent member goes last, in either order. By a function key the list may hold anything — records, dicts — and is ranked by the text the function answers for each member; an absent answer goes last. The settings record is last, and `"asc"` is the default order. Every member (or every answer) must be text: a list of numbers is `Number.sort`'s; one whose members the checker does not know is written out first (`map(xs, (x) => "${x}")`), which is not for records or lists.

```
names = Text.join(Text.sort(Dict.keys(by_owner)), ", ")
```
```
alphabetical = Text.sort(people, (p) => p.Name)
```

### Text.startsWith

`Text.startsWith(text, prefix)` → `boolean` — whether the text starts with `prefix`. An empty prefix is true. A text that may be absent is refused: test it first.

These text functions count and cut by what a person sees as one character, as `Text.length` does: a flag or an accented letter is never cut in two, and a match starts and ends where characters do. A count, a length or a place is a whole number.

```
reply = Text.startsWith(msg.Subject, "Re:")
```

### Text.endsWith

`Text.endsWith(text, suffix)` → `boolean` — whether the text ends with `suffix`. An empty suffix is true.

### Text.replaceAll

`Text.replaceAll(text, each, with)` → `text` — every match of `each` replaced by `with`, as written: `$&` in `with` is text. An empty `each` replaces nothing.

```
slug = Text.replaceAll(Text.lower(deal.Name), " ", "-")
```

### Text.trimStart

`Text.trimStart(text)` → `text` — the text without its leading whitespace.

### Text.trimEnd

`Text.trimEnd(text)` → `text` — the text without its trailing whitespace.

### Text.removePrefix

`Text.removePrefix(text, prefix)` → `text` — the text without `prefix`; unchanged when it does not start with it.

```
subject = Text.removePrefix(msg.Subject, "Re: ")
```

### Text.removeSuffix

`Text.removeSuffix(text, suffix)` → `text` — the text without `suffix`; unchanged when it does not end with it.

### Text.crop

`Text.crop(text, before)` → `text` — the text from the first match of `before` on; the whole text when there is none.

### Text.splitOnce

`Text.splitOnce(text, on)` → `[text, text] | absent` — what comes before the first match of `on` and what comes after, nothing trimmed. Absent when there is no match.

```
pair = Text.splitOnce("plan=pro", "=") ?? ["", ""]
```

### Text.repeat

`Text.repeat(text, times)` → `text` — the text repeated; 0 or fewer times is empty. A run that would build a text past the host's text limit fails before it builds.

### Text.capitalise

`Text.capitalise(text)` → `text` — the first character in upper case and the rest in lower case.

### Text.first

`Text.first(text)` → `text | absent` — the first character; absent for empty text.

### Text.last

`Text.last(text)` → `text | absent` — the last character; absent for empty text.

### Text.slice

`Text.slice(text, start, end?)` → `text` — the characters from `start` up to, not including, `end`, as JavaScript's `slice` takes them: a negative place counts from the end, no `end` is to the end, and a `start` at or past `end` is empty. The second number is an end, not a length.

```
inner = Text.slice(code, 1, -1)
```

### Text.dropStart

`Text.dropStart(text, count)` → `text` — the text without its first `count` characters. 0 or below is the whole text; past its length is empty.

### Text.dropEnd

`Text.dropEnd(text, count)` → `text` — the text without its last `count` characters. 0 or below is the whole text; past its length is empty.

### Text.padStart

`Text.padStart(text, length, pad)` → `text` — the text with `pad` before it until it is `length` characters; the pad repeats and is cut to fit. A text that long already, or an empty pad, is unchanged.

```
invoice = Text.padStart(Number.toText(n), 6, "0")
```

### Text.padEnd

`Text.padEnd(text, length, pad)` → `text` — as `Text.padStart`, with the pad after the text.

### Text.reverse

`Text.reverse(text)` → `text` — the characters turned around; an accent stays on its letter.

### Text.popGrapheme

`Text.popGrapheme(text)` → `[text, text] | absent` — the first character and the rest; absent for empty text.

### Text.toGraphemes

`Text.toGraphemes(text)` → a list of text — each character as a person sees it; `[]` for empty text.

### Text.toCodePoints

`Text.toCodePoints(text)` → a list of numbers — the Unicode code points; an accent written as two code points is two. `[]` for empty text.

### Text.fromCodePoint

`Text.fromCodePoint(numbers)` → `text | absent` — the text a list of code points makes. Absent if any member is no Unicode scalar value.

## Json

### Json.stringify

`Json.stringify(value)` → `text`, always present — any value written out as JSON text for a prompt, the same bytes every time it is the same value (so a prompt that opens with it stays cacheable). The JSON has two-space indent and keys sorted at every level, so the order you wrote fields in never shows. A record is its fields, plus one key per edge it carries holding the nodes on that edge as a list (always a list, even for one node). A dict, list or record inside the value is written out the same way. Absent is `null` (a record's absent field keeps its key; a whole absent value is the text `null`). Dates and datetimes are ISO text; a file is `{ contentType, kind: "file", name, size }`, never its contents. A record read live from a system is refused (build a dict of the fields you want).

```
card = Json.stringify({ name: "Acme", stage: c.Stage })
# two lines of "name" and "stage", sorted, indented two spaces, inside braces
```

## Number

### Number.abs

`Number.abs(number)` → `number`, the absolute value.

```
diff = Number.abs(before - after)
```

### Number.round

`Number.round(number)` → `number`, rounded to the nearest whole number (a half rounds away from zero: 2.5 is 3, -2.5 is -3).

```
pct = Number.round(score * 100)
```

### Number.toPrecision

`Number.toPrecision(number, places)` → `number` — a number rounded to `places` decimal places: it is multiplied by ten to the `places`, rounded to the nearest whole number (a half away from zero) and divided again, so `Number.toPrecision(2.345, 2)` is 2.35. A negative `places` rounds to tens, hundreds and so on (`Number.toPrecision(1234, -2)` is 1200), and `places` is cut to a whole number first. The number is held as a binary fraction, so one that looks like an exact half may sit just below it: `Number.toPrecision(1.005, 2)` is 1, not 1.01. Where ten to the `places`, or the number times it, is too large to hold, there is nothing to round at that scale: the number is unchanged for a positive `places` and 0 for a negative one (`Number.toPrecision(1e10, 300)` is 1e10, `Number.toPrecision(2, 400)` is 2, `Number.toPrecision(5, -400)` is 0). A rounding that would pass the largest number leaves the number unchanged too (`Number.toPrecision(1.7e308, -308)` is 1.7e308). Absent when `places` is absent or not a finite number.

```
price = Number.toPrecision(net * 1.2, 2)
```

### Number.floor

`Number.floor(number)` → `number`, rounded down.

```
pages = Number.floor(Text.length(text) / 3000)
```

### Number.ceil

`Number.ceil(number)` → `number`, rounded up.

```
batches = Number.ceil(count(rows) / 50)
```

### Number.parse

`Number.parse(text)` → `number | absent` — the number a text holds, its spaces trimmed (`Number.parse(" 12 ")` is `12`), and absent when the text holds no number (`Number.parse("12 kg")`). It takes text, or a value the checker cannot type (a model's answer): it is where such a value is read into a number. A number is already a number, so write it alone. Guard it (`n != null`) or give it a fallback (`??`, `?:`) where a value is required.

```
n = Number.parse(msg.Subject) ?: 0
crm-[t:Teams WHERE t.`Team Size` <= Number.parse(m.Body)]->
```

### Number.format

`Number.format(number, style)` → `text | absent` — a number written out. `style` is a literal, checked when you save: `"compact"` abbreviates with K/M/B/T, one decimal at most and no trailing `.0`; `"grouped"` adds thousands separators, keeping a decimal part up to two places.

```
short = Number.format(1200000, "compact")   # "1.2M"
long  = Number.format(1200000, "grouped")   # "1,200,000"
```

### Number.toText

`Number.toText(number)` → `text`, and `text | absent` when `number` may be absent — a number in its shortest digits, exactly as interpolation (`"${n}"`) writes it: `Number.toText(2)` is `"2"`, `Number.toText(1.5)` is `"1.5"`, `Number.toText(1e21)` is `"1e+21"`, and `-0` is `"0"`. It takes a number only: a value the checker cannot type is read with `Number.parse` first. `Number.format` is the one that rounds and groups a number for a person to read.

```
label = Number.toText(1.5)   # "1.5"
```

### Number.sum

`Number.sum(list of number)` → `number`, always present, reads any order — the total. An absent member is skipped, and `0` is the total of an empty list or of one with no member present. Every member must be a number: convert text first (`map(xs, (x) => Number.parse(x))`; a member that does not read as a number is then absent, and skipped). At run time a member that is not a number (only a module that hands back other than it declares can make one) is read as `+` reads it: text that reads as a number is that number, `true` is 1, and anything else makes the answer absent; the same holds for `Number.average`, `Number.smallest` and `Number.largest`.

```
total = Number.sum(co-[o:Orders]->.Amount)
```

### Number.average

`Number.average(list of number)` → `number | absent`, reads any order — the mean of the members present. An absent member is skipped; absent over an empty list or one with no member present. Every member must be a number.

```
average = Number.average(co-[o:Orders]->.Amount) ?? 0
```

### Number.smallest

`Number.smallest(list of number)` → `number | absent`, reads any order — the smallest member. An absent member is skipped; absent over an empty list or one with no member present. Every member must be a number.

```
cheapest = Number.smallest(co-[o:Orders]->.Amount)
```

### Number.largest

`Number.largest(list of number)` → `number | absent`, reads any order — the largest member. An absent member is skipped; absent over an empty list or one with no member present. Every member must be a number.

```
biggest = Number.largest(co-[o:Orders]->.Amount)
```

### Number.sort

`Number.sort(list of number)` / `Number.sort(list, { order: "desc" })` / `Number.sort(list, (r) => r.score)` / `Number.sort(list, (r) => r.score, { order: "desc" })` → the same members in order, always present (reads any order in, answers an ordered list): smallest first, or largest first with `{ order: "desc" }`. An absent member goes last, in either order, as does one that reads as no number at run time. By a function key the list may hold anything — records, dicts — and is ranked by the number the function answers for each member; an answer that is absent (`Number.parse` of text that is no number) goes last. The settings record is last, and `"asc"` is the default order. Every member (or every answer) must be a number: convert text in the key (`(r) => Number.parse(r.Score)`) or rank it as text with `Text.sort`.

```
ranked = Number.sort(rows, (r) => r.score, { order: "desc" })
```
```
top_amount = first(Number.sort(co-[o:Orders]->.Amount, { order: "desc" })) ?? 0
```

### Number.max

`Number.max(a, b)` → `number`, the larger of two numbers. The largest of a list is `Number.largest(list)`.

```
fee = Number.max(amount * 0.02, 5)
```

### Number.min

`Number.min(a, b)` → `number`, the smaller of two numbers. The smallest of a list is `Number.smallest(list)`.

### Number.pow

`Number.pow(base, exponent)` → `number | absent`, the base raised to the exponent. Absent for a negative base with a fractional exponent, for 0 to a negative exponent, and for an answer past the largest number.

```
grown = (Number.pow(1.05, years) ?? 0) * amount
```

### Number.sqrt

`Number.sqrt(x)` → `number | absent`; absent below 0.

### Number.exp

`Number.exp(x)` → `number | absent`, e raised to `x`; absent past the largest number.

### Number.log

`Number.log(x)` → `number | absent`, the natural logarithm; absent for 0 or below.

### Number.modulo

`Number.modulo(a, b)` → `number | absent`, the remainder with the sign of `b`: `Number.modulo(-3, 2)` is 1, where `-3 % 2` is -1. Absent when `b` is 0.

### Number.trunc

`Number.trunc(x)` → `number`, the fraction dropped towards 0: `Number.trunc(-1.5)` is -1.

### Number.product

`Number.product(list of number)` → `number`, reads any order — the members multiplied together. An absent member is skipped, and an empty list is 1.

### Number.looselyEquals

`Number.looselyEquals(a, b, tolerance)` → `boolean`, whether `a` and `b` differ by at most `tolerance`. A negative tolerance is never met.

### Number.toBaseText

`Number.toBaseText(n, base)` → `text | absent`, a whole number in a base from 2 to 36, in upper case digits: `Number.toBaseText(255, 16)` is `"FF"`, `Number.toBaseText(-10, 2)` is `"-1010"`. Absent for another base, a fraction, or a number past 2^53 - 1.

### Number.baseParse

`Number.baseParse(text, base)` → `number | absent`, the whole number `text` writes in a base from 2 to 36, digits in either letter case after an optional `-`: `Number.baseParse("ff", 16)` is 255. Absent for another base, a character that is no digit of the base, or a number past 2^53 - 1.

### Number.bitwiseAnd

`Number.bitwiseAnd(a, b)` → `number | absent`, the bits two whole numbers share, read as two's complement: `Number.bitwiseAnd(12, 10)` is 8. Absent for a fraction or a number past 2^53 - 1, as every bitwise function is.

### Number.bitwiseOr

`Number.bitwiseOr(a, b)` → `number | absent`, the bits either number has.

### Number.bitwiseExclusiveOr

`Number.bitwiseExclusiveOr(a, b)` → `number | absent`, the bits only one of the numbers has.

### Number.bitwiseNot

`Number.bitwiseNot(n)` → `number | absent`, every bit flipped: `Number.bitwiseNot(5)` is -6.

### Number.bitwiseShiftLeft

`Number.bitwiseShiftLeft(n, by)` → `number | absent`, the bits moved left; absent when the answer passes 2^53 - 1.

### Number.bitwiseShiftRight

`Number.bitwiseShiftRight(n, by)` → `number | absent`, the bits moved right, keeping the sign: `Number.bitwiseShiftRight(-16, 2)` is -4.

### Number.random

`Number.random(max)` → `number`, a whole number chosen at random from 0 up to, not including, `max`: `Number.random(6) + 1` rolls a die. It is `Number.floor` of a fraction times `max`, so 0 answers 0, a negative `max` answers from `max` up to 0, and 2.5 answers 0, 1 or 2. A fraction is `Number.random(1000000) / 1000000`.

Each run has a seed, which its host makes fresh and keeps with the run. Each draw is fixed by the seed and where the call is in the program, so a run that waits draws as one that never waited, and `listen-fire run --seed <n>` repeats a run. `listen-fire runs show` shows the seed and each draw. These numbers are for choosing at random; they are not for secrets, tokens or anything an attacker must not guess. A listen's filter or an await's `WHERE` cannot draw, as it cannot read the clock.

### Number.range

`Number.range(from, to, f, start)` → what `f` last returned, `f` being `(carried, n) => …` for each whole `n` from `from` up to, not including, `to`. It counts down when `from` is larger; equal ends run nothing and answer `start`.

```
total = Number.range(0, 4, (carried, n) => carried + n, 0)   # 6
```

## Date

### Date.parse

`Date.parse(text)` → `date | absent` — a written date read as an ISO date; unreadable text (including an ambiguous numeric form like `"12/03/2026"`) is absent rather than a guess. It takes text, or a value the checker cannot type (a model's answer): it is where such a value is read into a date.

```
d = Date.parse("12 March 2026")   # "2026-03-12"
```

A text that holds a time of day as well is read with `DateTime.parse`, and its calendar date in UTC is `DateTime.toDate` of that:

```
due = DateTime.toDate(DateTime.parse(m.Body))
if (due == null) { fail("no date in the body") }
crm-[s:Tasks WHERE s.`Snoozed Until` <= due]->
```

### Date.addDays

`Date.addDays(date, days)` → `date`, and `date | absent` when `date` may be absent — a date shifted by whole days. It takes a date only: text, or a value the checker cannot type, is read with `Date.parse` first, and a date and time is `DateTime.toDate` of it.

```
deadline = Date.addDays(@current_date, 14)
```

### Date.daysBetween

`Date.daysBetween(from, to)` → `number`, and `number | absent` when either may be absent — the whole calendar days from `from` to `to`, negative when `to` is the earlier, so `Date.daysBetween(d, Date.addDays(d, n))` is `n`. It takes two dates only: text, or a value the checker cannot type, is read with `Date.parse` first (text that reads as no date is absent: test it), and a date and time is `DateTime.toDate` of it. Dates can't be subtracted with `-`; this is the difference.

```
days   = Date.daysBetween(Date.today("Europe/London"), event)   # 14 when event is two weeks away
urgent = days < 14
```

### Date.format

`Date.format(value, pattern)` → `text`, and `text | absent` when `value` may be absent — a date written out for a person to read, from the tokens `YYYY YY MMMM MMM MM M DD D dddd ddd HH H mm m ss s`; anything that is not a letter prints as written, and a time token prints midnight. It takes a date only: a date and time is written with `DateTime.format`, and a value the checker cannot type is read with `Date.parse` first. The pattern is a literal, checked when you save.

```
line = Date.format(@current_date, "MMMM D, YYYY")   # "August 31, 2026"
```

### Date.today

`Date.today(zone)` → `date`, always present — the calendar date it is right now in a place, reading the run's pinned instant (not a live clock: every read in one run gives the same day). `zone` is a literal IANA name, checked when you save.

```
today = Date.today("Europe/Berlin")
```

### Date.earliest

`Date.earliest(list of date)` → `date | absent`, reads any order — the member at the earliest instant, as it was held (members are compared as instants, a date counting as midnight UTC). An absent member is skipped; absent over an empty list or one with no member present. Every member must be a date: convert text first (`map(xs, (x) => Date.parse(x))`; a member that does not read as a date is then absent, and skipped). At run time a member that reads as no date (text that is none, a boolean) is skipped too, and a member that is a number counts as epoch milliseconds. Of two members at the same instant the first in the list is answered.

```
first_due = Date.earliest(crm-[d:Deals]->.CloseDate)
```

### Date.latest

`Date.latest(list of date)` → `date | absent`, reads any order — the member at the latest instant, as it was held (members are compared as instants, a date counting as midnight UTC). An absent member is skipped; absent over an empty list or one with no member present. Every member must be a date: convert text first (`map(xs, (x) => Date.parse(x))`; a member that does not read as a date is then absent, and skipped). At run time a member that reads as no date (text that is none, a boolean) is skipped too, and a member that is a number counts as epoch milliseconds. Of two members at the same instant the first in the list is answered.

```
last_due = Date.latest(crm-[d:Deals]->.CloseDate)
```

### Date.sort

`Date.sort(list of date)` / `Date.sort(list, { order: "desc" })` / `Date.sort(list, (r) => r.CloseDate)` / `Date.sort(list, (r) => r.CloseDate, { order: "desc" })` → the same members in order, always present (reads any order in, answers an ordered list): earliest first, or latest first with `{ order: "desc" }`. Members are compared as instants, a date counting as midnight UTC, and read as `Date.earliest` reads them: an absent member goes last in either order, as does one that reads as no date at run time (text that is none, a boolean), and a number counts as epoch milliseconds. So `Date.earliest(xs)` is the first of `Date.sort(xs)` that is a date, and `Date.latest(xs)` the first of `Date.sort(xs, { order: "desc" })`. Members at the same instant keep their order. By a function key the list may hold anything and is ranked by the date the function answers for each member; an absent answer goes last. The settings record is last, and `"asc"` is the default order. Every member (or every answer) must be a date: convert text in the key (`(r) => Date.parse(r.Due)`).

```
by_close = Date.sort(deals, (d) => d.CloseDate)
```

## DateTime

### DateTime.at

`DateTime.at(date, time, zone)` → `datetime`, and `datetime | absent` when `date` may be absent — the instant a wall-clock time on a date names in a place. It takes a date only: text, or a value the checker cannot type, is read with `Date.parse` first, and a date and time is `DateTime.toDate` of it. `time` and `zone` are literals, checked when you save. Move days with `Date.addDays` and anchor each end of a window separately — a daylight-saving change then takes care of itself.

```
win_end = DateTime.at(today, "07:00", "Europe/Berlin")
```

### DateTime.toIso

`DateTime.toIso(value)` → `text`, and `text | absent` when `value` may be absent — a date and time written as a full ISO 8601 UTC timestamp, with milliseconds. It takes a date and time only: text, or a value the checker cannot type, is read with `DateTime.parse` first, and a date is midnight UTC with `DateTime.at(d, "00:00", "UTC")`.

```
iso = DateTime.toIso(DateTime.parse("2026-03-05 10:00:30+01:00"))   # "2026-03-05T09:00:30.000Z"
```

### DateTime.parse

`DateTime.parse(text)` → `datetime | absent` — a written date and time read as an instant, written in UTC with milliseconds: `DateTime.parse("2026-03-12T10:00:00+01:00")` is `"2026-03-12T09:00:00.000Z"`. A text with a time of day is read as ISO 8601 / RFC 3339 only, the date and the time parted by `T` or by one space (`"2026-03-12 10:00:00+01:00"`, as Postgres writes one, is the same instant), and an offset may be hours alone (`"2026-03-12 10:00:00+01"`, also as Postgres writes it), and with no offset it is UTC; a date alone (any form `Date.parse` reads, such as `"12 March 2026"`) is midnight UTC. Unreadable text is absent. It takes text, or a value the checker cannot type (a model's answer): it is where such a value is read into a date and time.

```
sent = DateTime.parse("2026-03-12T10:00:00+01:00")   # "2026-03-12T09:00:00.000Z"
```

A module's text field is read the same way; a date is midnight UTC with `DateTime.at(d, "00:00", "UTC")`:

```
sent = DateTime.parse(m.Date)
```

### DateTime.toDate

`DateTime.toDate(datetime)` → `date`, and `date | absent` when `datetime` may be absent — the calendar date of the instant in UTC, whatever offset it was written with: `"2026-03-12T23:30:00-05:00"` is `"2026-03-13"`. It takes a date and time only: text, or a value the checker cannot type, is read with `DateTime.parse` first.

```
day = DateTime.toDate(DateTime.parse("2026-03-12T23:30:00-05:00"))   # "2026-03-13"
```

### DateTime.format

`DateTime.format(datetime, pattern)` → `text`, and `text | absent` when `datetime` may be absent — a date and time written out for a person to read, from its UTC fields, with the tokens of `Date.format` (`YYYY YY MMMM MMM MM M DD D dddd ddd HH H mm m ss s`); anything that is not a letter prints as written. It takes a date and time only: text, or a value the checker cannot type, is read with `DateTime.parse` first. The pattern is a literal, checked when you save.

```
line = DateTime.format(DateTime.parse("2026-03-12T23:30:00-05:00"), "YYYY-MM-DD HH:mm")   # "2026-03-13 04:30"
```

### DateTime.earliest

`DateTime.earliest(list of datetime)` → `datetime | absent`, reads any order — the member at the earliest instant, as it was held (`"2026-01-01T09:30:00+00:00"` is earlier than `"2026-01-01T10:00:00Z"`, whatever their offsets). An absent member is skipped; absent over an empty list or one with no member present. Every member must be a datetime: convert text first (`map(xs, (x) => DateTime.parse(x))`; a member that does not read as a date and time is then absent, and skipped). At run time a member that reads as no instant (text that is none, a boolean) is skipped too, and a member that is a number counts as epoch milliseconds. Of two members at the same instant the first in the list is answered, so for date and times read from an unordered walk the answer's text can differ while its instant is the same.

```
first_sent = DateTime.earliest(inbox-[m:Messages]->.Date)
```

### DateTime.latest

`DateTime.latest(list of datetime)` → `datetime | absent`, reads any order — the member at the latest instant, as it was held. An absent member is skipped; absent over an empty list or one with no member present. Every member must be a datetime: convert text first (`map(xs, (x) => DateTime.parse(x))`; a member that does not read as a date and time is then absent, and skipped). At run time a member that reads as no instant (text that is none, a boolean) is skipped too, and a member that is a number counts as epoch milliseconds. Of two members at the same instant the first in the list is answered, so for date and times read from an unordered walk the answer's text can differ while its instant is the same.

```
last_sent = DateTime.latest(inbox-[m:Messages]->.Date)
```

### DateTime.sort

`DateTime.sort(list of datetime)` / `DateTime.sort(list, { order: "desc" })` / `DateTime.sort(list, (m) => m.Date)` / `DateTime.sort(list, (m) => m.Date, { order: "desc" })` → the same members in order, always present (reads any order in, answers an ordered list): earliest first, or latest first with `{ order: "desc" }`. Members are compared as instants, whatever their offsets, and read as `DateTime.earliest` reads them: an absent member goes last in either order, as does one that reads as no instant at run time (text that is none, a boolean), and a number counts as epoch milliseconds. Members at the same instant keep their order. By a function key the list may hold anything and is ranked by the date and time the function answers for each member; an absent answer goes last. The settings record is last, and `"asc"` is the default order. Every member (or every answer) must be a datetime: convert text in the key (`(m) => DateTime.parse(m.Sent)`).

```
newest_first = DateTime.sort(messages, (m) => m.Date, { order: "desc" })
```

## Boolean

### Boolean.toText

`Boolean.toText(boolean)` → `text`, and `text | absent` when `boolean` may be absent — `"true"` or `"false"`, exactly as interpolation writes a boolean. It takes a boolean only: no function reads a value as a boolean, so the text of a value the checker cannot type is written with interpolation, `"${x}"`, in place of the call.

```
shown = Boolean.toText(true)   # "true"
```

## Currency

### Currency.numberFromFigure

`Currency.numberFromFigure(figure)` → `number | absent`, absent when the text holds no figure — the numeric amount in a money figure.

```
amount = Currency.numberFromFigure("£1.2m")   # 1200000
```

### Currency.codeFromFigure

`Currency.codeFromFigure(figure)` → `text | absent`, absent when the text names no currency — the ISO currency code in a money figure.

```
code = Currency.codeFromFigure("£1.2m")   # "GBP"
```

### Currency.formatFigure

`Currency.formatFigure(number, code)` → `text | absent` — a number as a money figure, the inverse of `Currency.numberFromFigure`: a symbol where the code has one, the ISO code after a space where it doesn't, the bare number for an empty or unrecognised code. `code` may be any expression, not only a literal.

```
line = Currency.formatFigure(1200000, "EUR")   # "€1.2M"
chf  = Currency.formatFigure(1200000, "CHF")   # "1.2M CHF"
```

## Url

### Url.host

`Url.host(text)` → `text | absent` — the host, lowercased and otherwise verbatim (`www.` kept, no port, no path). Takes a full URL (`https://acme.com`) or a scheme-less address (`acme.com`, `acme.com:8080`, `www.Acme.com/path`) — the bare form is read as if `http://` were in front of it. Absent for an email (`joe@acme.com` names an account, not a host) and for text that names no address at all.

```
host  = Url.host("https://WWW.Acme.com:8080/deals/1")   # "www.acme.com"
host2 = Url.host("acme.com")                             # "acme.com" — no scheme needed
```

The other Url functions read a URL by RFC 3986, not as `Url.host` does: nothing is lower cased or added, and an address with no scheme (`acme.com`) is a path.

### Url.parse

`Url.parse(text)` → `{ scheme, userinfo, host, port, path, query, fragment } | absent` — the URL's seven parts, each absent where the URL has none, `port` a number and `path` always text. Absent for text that is no URL (a space, a broken percent escape, a port past the largest number).

```
parts = Url.parse("https://acme.com:8080/a?b=c#d") ?? { path: "" }
port  = parts.port ?? 443
```

### Url.toText

`Url.toText(parts)` → `text` — the parts `Url.parse` answers, written as text, a part left out where it is absent. A path with a host before it starts with a slash. A part of the wrong type fails the run.

```
link = Url.toText({ scheme: "https", host: "acme.com", path: "/deals", query: "id=7" })   # "https://acme.com/deals?id=7"
```

### Url.origin

`Url.origin(text)` → `text | absent` — the scheme, host and port of an `http` or `https` URL, lower cased, without the scheme's own port. Absent for any other scheme and for a URL with no host.

### Url.merge

`Url.merge(base, relative)` → `text | absent` — `relative` resolved against `base` as RFC 3986 says (`..` and `.` resolved, a trailing slash kept). Absent when `base` has no scheme and host, or either is no URL.

```
next = Url.merge("https://acme.com/a/b", "../c") ?? ""   # "https://acme.com/c"
```

### Url.pathSegments

`Url.pathSegments(path)` → `text[]` — the segments of a path, `.` and `..` resolved and empty segments dropped, each as written (still percent encoded).

### Url.parseQuery

`Url.parseQuery(query)` → `[text, text][] | absent` — each `key=value` of a query as a pair, both percent decoded and a `+` read as a space. A key with no `=` has the value `""`. Absent for a broken escape.

```
pairs = Url.parseQuery("a=1&b=x%20y") ?? []   # [["a", "1"], ["b", "x y"]]
```

### Url.queryToText

`Url.queryToText(pairs)` → `text` — pairs of a key and a value written as a query, each percent encoded. `[]` is the empty text.

### Url.percentEncode

`Url.percentEncode(text)` → `text` — every character but letters, digits and `-._~` written as the percent escapes of its UTF-8 bytes. It writes `!'()*` too, which JavaScript's `encodeURIComponent` leaves.

### Url.percentDecode

`Url.percentDecode(text)` → `text | absent` — the text a percent encoding stands for. A `+` stays a plus. Absent for a broken escape and for bytes that are no text.

## List

### List.includes

`List.includes(list, value)` → `boolean` — whether the list holds `value`. The same test as `IN` in a `WHERE`.

```
known = List.includes(["won", "lost"], deal.Stage)
```

### List.last

`List.last(list)` → `T | absent` — the same ordering requirement as `first`, reading the other end.

```
newest = List.last(DateTime.sort(co-[o:Orders]->.`Placed At`))
```

### List.from

`List.from(list | walk)` → a list, always present (empty rather than absent), reads any order but keeps the source's order when it has one. Materialises a walk into an ordinary list value — the form to reach for when a later fold (`Text.join`, `first`, `xs[n]`) needs one and the walk itself has none to give.

```
names = List.from(co-[p:People]->.Name)
```

### List.compact

`List.compact(a, b, c, …)` → a flat list of the arguments with nulls dropped, always present. A list argument flattens one level in, so `List.compact` is the way to combine several possibly-empty values (or lists of them) into one list.

```
Tags: List.compact("inbound", region, [`Sub Tag`])
```

### List.groupBy

`List.groupBy(list, key)` → a dict of lists, always present — files each member under the key its function answers. The values carry the members' own shape (a dict literal's fields read straight off a group); the keys are data, so a lookup with `by[key]` is always `T | absent` even against a literal string. `Dict.keys(by)` lists the keys and `Dict.entries(by)` each key with its group, in no order: sort them (`Text.sort`) for a line per key (patterns#group-and-count).

```
by = List.groupBy(rows, (r) => { return r.thesis })
```

### List.keyBy

`List.keyBy(list, key)` → a dict of members, one per key, always present — a repeated key fails the run, naming it. Same shape-carrying and key-lookup rules as `List.groupBy`.

```
byId = List.keyBy(co-[p:People]->, (p) => { return p.Email })
```

### List.distinct

`List.distinct(list)` → a list, always present — each member once, two members the same when `==` says so. The members are plain values (text, numbers, dates): a walk already reaches each record once. Each is kept where it first appears, so an ordered list stays in order; a walk's members, which come in no order, stay in none, and need a sort by their type (`Text.sort`, `Number.sort`) before `first`, `Text.join` or `reduce`.

```
owners = Text.sort(List.distinct(map(open, (t) => t.Assignee ?? "Unassigned")))
```

### List.take

`List.take(list, count)` → a list, the first `count` members. 0 or below is `[]`; past the list is the whole list.

These work on any member type, records included, and answer a list of what they are given: the three largest deals are deals, so you can read their fields, link them and write to them. A list that comes back in no order, such as a walk with no `ORDER BY`, has no first members: `List.take`, `drop`, `rest`, `reverse`, `split`, `zip`, `strictZip`, `unzip`, `transpose`, `interleave`, `intersperse`, `window`, `windowBy2`, `sizedChunk`, `keyFind`, `keyPop` and `keySet` refuse it. Order the walk, or sort the list first. A count, a size or a place is a whole number.

```
deals = crm-[d:Deals ORDER BY d.Amount DESC]->
top3  = List.take(deals, 3)
```

### List.drop

`List.drop(list, count)` → a list without its first `count` members. 0 or below is the whole list; past the list is `[]`.

### List.rest

`List.rest(list)` → `list | absent`, the list without its first member; absent for `[]`.

### List.reverse

`List.reverse(list)` → a list, turned around.

### List.split

`List.split(list, at)` → `[list, list]`, cut after the first `at` members. 0 or below is `[[], list]`; past the list is `[list, []]`.

### List.zip

`List.zip(a, b)` → a list of pairs, `[a[0], b[0]]` and so on, stopping at the shorter list.

```
named = List.zip(owners, amounts)
```

### List.strictZip

`List.strictZip(a, b)` → `list | absent`, the pairs of `List.zip`; absent when the lengths differ.

### List.unzip

`List.unzip(pairs)` → `[firsts, seconds]`, a list of pairs taken apart. `[]` is `[[], []]`.

### List.transpose

`List.transpose(lists)` → a list of columns: `List.transpose([[1, 2, 3], [4, 5, 6]])` is `[[1, 4], [2, 5], [3, 6]]`. A shorter row adds what it has.

### List.interleave

`List.interleave(lists)` → one list, a member from each list in turn: `List.interleave([[1, 2], [10, 20]])` is `[1, 10, 2, 20]`. A list that has run out is skipped.

### List.intersperse

`List.intersperse(list, between)` → a list with `between` put between the members: `List.intersperse([1, 2, 3], 0)` is `[1, 0, 2, 0, 3]`.

### List.window

`List.window(list, size)` → every run of `size` neighbouring members: `List.window([1, 2, 3, 4], 2)` is `[[1, 2], [2, 3], [3, 4]]`. A size past the list is `[]`; a size below 1 fails the run.

### List.windowBy2

`List.windowBy2(list)` → a list of pairs, each member with the next: `List.windowBy2([1, 2, 3])` is `[[1, 2], [2, 3]]`. Fewer than 2 members is `[]`.

### List.sizedChunk

`List.sizedChunk(list, size)` → pieces of `size` members; the last may be shorter. A size below 1 fails the run.

### List.repeat

`List.repeat(value, times)` → a list of `value` repeated; 0 or fewer times is `[]`.

### List.combinations

`List.combinations(list, size)` → every way to choose `size` members, in the list's order: `List.combinations([1, 2, 3], 2)` is `[[1, 2], [1, 3], [2, 3]]`. Size 0 is `[[]]`; past the list is `[]`.

### List.combinationPairs

`List.combinationPairs(list)` → every pair of two members, in the list's order: `List.combinationPairs([1, 2, 3])` is `[[1, 2], [1, 3], [2, 3]]`. Fewer than 2 members is `[]`.

### List.permutations

`List.permutations(list)` → every order the members can come in; `[]` is `[[]]`. `List.permutations`, `List.combinations` and `List.repeat` fail the run, before building, when the answer would hold more members than one list may (`maxCollectionItems`, 1,000,000 unless the host sets it).

### List.flat

`List.flat(lists)` → one list, one level deep; an absent member is skipped.

### List.keyFind

`List.keyFind(pairs, key)` → the value of the first pair whose first member is `key` (equal as `==` compares), or absent. The four `key` functions compare keys with `==`, so a key is a plain value (text, a number, a boolean or a date); a value may be a record.

```
rate = List.keyFind([["EUR", 1.1], ["GBP", 1.3]], "GBP") ?? 1
```

### List.keyFilter

`List.keyFilter(pairs, key)` → the values of every pair whose first member is `key`; none is `[]`. It reads any order.

### List.keyPop

`List.keyPop(pairs, key)` → `[value, pairs left] | absent`, the first match's value and the pairs without it; absent when none matches.

### List.indexMap

`List.indexMap(list, f)` or `List.indexMap(list, f, settings)` → a list of what `(member, i) => …` returned, `i` counting from 0. `map` hands its function the member only, so a position comes from this one. `settings` are `map`'s.

These hand their function exactly the arguments shown, and need an ordered list, as `reduce` does (`List.flatMap` takes any list). A function may `await`, as one handed to `map` may. The ones that carry a value or stop at a member run one member at a time and take no settings.

```
names    = crm-[d:Deals ORDER BY d.Amount DESC]-> { return d.Name }
numbered = List.indexMap(names, (name, i) => "${i + 1}. ${name}")
```

### List.indexFold

`List.indexFold(list, f, start)` → what `(carried, member, i) => …` last returned, `i` counting from 0; `[]` is `start`.

### List.map2

`List.map2(a, b, f)` or `List.map2(a, b, f, settings)` → a list of what `(x, y) => …` returned for each pair, stopping at the shorter list.

### List.mapFold

`List.mapFold(list, f, start)` → `[carried, ys]`: `f` is `(carried, member) => [next carried, y]`, and `ys` lists every `y`. `[]` is `[start, []]`.

### List.reduceRight

`List.reduceRight(list, f, start)` → what `(carried, member) => …` last returned, from the last member to the first; `[]` is `start`. Its function is handed no position or list.

### List.foldUntil

`List.foldUntil(list, f, start)` → the `value` of the first `{ value, done: true }` that `(carried, member) => { value, done }` returns, or of the last one; `[]` is `start`. It calls `f` on no member after the one that is done.

### List.scan

`List.scan(list, f, start)` → a list of each value `(carried, member) => …` carries, in order; the start is not in it, and `[]` is `[]`.

### List.takeWhile

`List.takeWhile(list, test)` → the first members while `test` answers `true`. It tests no member after the first that fails.

### List.dropWhile

`List.dropWhile(list, test)` → the members from the first one `test` does not answer `true` for. It tests no member after that one.

### List.splitWhile

`List.splitWhile(list, test)` → `[taken, rest]`, cut at the first member `test` does not answer `true` for.

### List.chunk

`List.chunk(list, key)` → a list of runs of members side by side whose keys are `==`: `List.chunk([1, 1, 2, 3, 3], (x) => x % 2)` is `[[1, 1], [2], [3, 3]]`. The key is a plain value; `[]` is `[]`.

### List.flatMap

`List.flatMap(list, f)` or `List.flatMap(list, f, settings)` → the lists `(member) => list` returned, joined one level; an absent answer adds nothing.

### List.keySet

`List.keySet(pairs, key, value)` → the pairs with the first match's value set, or the pair added at the end.

### List.shuffle

`List.shuffle(list)` → the same members in an order chosen at random from the run's seed: `List.shuffle([1, 2, 3])` may be `[3, 1, 2]`. `[]` is `[]`.

### List.sample

`List.sample(list, count)` → up to `count` members chosen at random from the run's seed, in no order, so `first` refuses it. A count past the list is the whole list; 0 or below is `[]`.

## Dict

### Dict.keys

`Dict.keys(dict)` → a list of `text`, always present — each key once, in no order (a dict holds its keys as a set, as a walk answers its records). Sort it (`Text.sort`) before `first`, `Text.join` or `reduce`; each is refused on it unsorted.

```
by    = List.groupBy(open, (t) => t.Assignee ?? "Unassigned")
lines = map(Text.sort(Dict.keys(by)), (k) => "${k}: ${count(by[k] ?? [])}")
```

### Dict.values

`Dict.values(dict)` → a list of the dict's values, always present, in no order — for a `List.groupBy` dict, a list of its groups.

```
largest = Number.largest(map(Dict.values(by), (g) => count(g)))
```

### Dict.entries

`Dict.entries(dict)` → a list of `{ key, value }`, always present, in no order — each key with its value, read as `e.key` and `e.value` (`e.value` always present). Sort by the key for an order (`Text.sort(entries, (e) => e.key)`).

```
lines = map(Text.sort(Dict.entries(by), (e) => e.key), (e) => "${e.key}: ${count(e.value)}")
```

## File

### File.from

`File.from(content, "text")` → a `file` value, always present — turns text into a text file for a file-typed field. The content is kept as written, line breaks preserved. It takes text only: a number is written as text first (`File.from(Number.toText(n), "text")`), a list joined (`File.from(Text.join(lines, "\n"), "text")`), and a value the checker cannot type written with interpolation (`File.from("${x}", "text")`).

```
File: File.from(digest, "text")
```

### pdf.render

A PDF is drawn by the `@lf/pdf` plugin: `pdf.render(content)` → a `file` value, the PDF, always present. The content is drawn as plain text, line breaks preserved. `{ pageSize: "a4" | "letter", margin, name }` is the settings record, last: `margin` in points from 0 to 200, `name` the file's name (`.pdf` is added when missing; the default is `movement-artifact.pdf`). A character the default writer has no glyph for (anything outside Latin-1 and the common punctuation) is drawn as `?` and the run is warned, naming `@lf/pdf`.

```
import { `@lf/pdf` as pdf } from plugins

File: pdf.render(digest)
File: pdf.render(digest, { pageSize: "letter", name: "Q3 report" })
```

### web.render

`web.render(content)` → a `file` value, the PDF, always present: the `@lf/web` plugin draws text or HTML with the host's browser, so HTML keeps its layout. It takes the same settings record as `pdf.render` (`{ pageSize, margin, name }`) and is refused on a host with no browser.

```
import { `@lf/web` as web } from plugins

File: web.render(emailBody, { name: "Message" })
```

### File.read

`File.read(file)` → `text | absent` — the text in a file. An extraction reads a file in its content itself; reach for `File.read` when you want the text in hand to cut, measure, or pass to a plugin.

```
text = File.read(f.File)
```
