import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import type { Chapter } from '../types';

// The built-ins reference travels with the language: the language service's
// hover reads the same file when it is compiled, so the two cannot drift. In
// the repo it is read where the language keeps it; a build of this package
// carries a copy beside its own output (scripts/build-packages.cjs, and the
// api's build when it vendors the package), one level above this chapter.
const IN_THE_REPO = join(__dirname, '../../../crates/movement-language/src/builtins.md');
const BUILTINS_REFERENCE = existsSync(IN_THE_REPO) ? IN_THE_REPO : join(__dirname, '../builtins.md');

export const builtins: Chapter = {
  id: 'builtins',
  title: 'Builtins',
  content: readFileSync(BUILTINS_REFERENCE, 'utf8'),
  engineClaims: [
    {
      construct: 'text and number helpers (Text.trim/lower/upper/length/split/concat, Number.abs/round/floor/ceil/parse/toText, List.compact, == null)',
      status: 'runs',
      probe: `
inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme

function \`Intake\`(m: <inbox-[:Emails]->>) {
  n    = Number.parse(m.Subject)
  tags = List.compact("inbound", Text.split(m.Subject, ";"))
  write crm-[:Companies]-> {
    unique by (\`Name\`)
    Name:        Text.upper(Text.trim(m.Subject))
    Description: Text.concat(Text.lower(m.From), " — ", Number.toText(Number.abs(Number.round(1.6))), "/", Number.toText(Number.floor(1.6)), "/", Number.toText(Number.ceil(1.6)), " — ", Number.toText(count(tags)))
    \`Team Size\` ?: n
  }
  big = Text.length(m.Body) > 500
  if (n == null) { fail("no number in the subject") }
}
`,
    },
    {
      construct: '?? and exists (including a walk WHERE form)',
      status: 'runs',
      probe: `
inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme

function \`Intake\`(m: <inbox-[:Emails]->>) {
  if (exists(m-[a:Attachments WHERE Text.includes(a.Name, "pdf")]->)) {
    write crm-[:Companies]-> {
      unique by (\`Name\`)
      Name: m.From ?? "unknown"
    }
  }
}
`,
    },
    {
      construct: 'the commutative aggregates (count, only) over a captured relationship, plus Text.join/first/List.last/xs[n] each over Text.sort',
      status: 'runs',
      probe: `
crm = connect \`@lf/attio\` using acme

function m(evt: <crm-[:CompanyChange]->>) {
  evt-[co:Company]-> {
    names = co-[p:Team]-> { return p.Name }
    n     = count(co-[p:Team]->)
    owner = only(co-[t:Team WHERE t.\`Job Title\` == "CEO"]->)
    newest = first(Text.sort(names))
    oldest = List.last(Text.sort(names))
    head   = Text.sort(names)[0]
    write co {
      Description: "\${n} people, \${Text.join(Text.sort(names), ", ")}, \${owner?.Name ?? "no CEO"}, \${newest ?? ""}/\${oldest ?? ""}/\${head ?? ""}"
    }
  }
}
`,
    },
    {
      construct: 'Number.sum/average/smallest/largest over a list of numbers',
      status: 'runs',
      probe: `
crm = connect \`@lf/attio\` using acme

function m(evt: <crm-[:CompanyChange]->>) {
  evt-[co:Company]-> {
    amounts = [1200, 400, 900]
    total   = Number.sum(amounts)
    average = Number.average(amounts)
    lowest  = Number.smallest(amounts)
    highest = Number.largest(amounts)
    write co {
      \`Team Size\` ?: total
      Description: "\${average}/\${Number.toText(lowest) ?? ""}/\${Number.toText(highest) ?? ""}"
    }
  }
}
`,
    },
    {
      construct: 'map/filter/reduce/List.groupBy/List.keyBy, a bare no-return map statement, and indexing a dict literal vs a List.groupBy result',
      status: 'runs',
      probe: `
crm  = connect \`@lf/attio\` using acme

function \`Roster\`(go: <manual-[:Invocation]->>) {
  d = { bucket: "a", packed: 3 }
  lead = d.bucket

  rows   = crm-[p:People ORDER BY p.Name]-> { return { name: p.Name, title: p.\`Job Title\` } }
  lines  = map(rows, (r) => { return r.name })
  kept   = filter(lines, (t) => { return Text.length(t) > 0 })
  total  = reduce(kept, (carried, t) => { return carried + Text.length(t) }, 0)
  by     = List.groupBy(rows, (r) => { return r.title })
  byName = List.keyBy(rows, (r) => { return r.name })
  own    = byName["founder@acme.com"]
  ceos   = by.CEO

  map(rows, (r) => {
    write crm-[:Companies]-> {
      unique by (\`Name\`)
      Name: r.name
    }
  })

  write crm-[:Companies]-> {
    unique by (\`Name\`)
    Name:        lead
    Description: "\${Text.join(kept, ", ")} (\${total} chars, has a founder entry: \${(own != null)}, groups: \${(ceos != null)})"
  }
}

listen to manual-[:Invocations]-> fire \`Roster\`
`,
    },
    {
      construct: 'members in declaration order, the c ? a : b conditional, and unary minus',
      status: 'runs',
      probe: `
chat = connect \`@lf/slack\` using team_workspace

type Thesis = <"Consumer" | "Infra" | "Health">

function \`Recap\`(go: <manual-[:Invocation]->>) {
  theses = members(<Thesis>)
  before = 10
  after  = 4
  delta  = -(after - before)
  lead   = theses[0]
  line   = lead != null ? "\${lead}" : ""

  ops = only(chat-[ch:Channels WHERE ch.Name == "ops"]->)
  if (ops == null) { fail("no #ops channel") }
  write ops-[:Messages]-> { Message: "\${Text.join(theses, ", ")} / \${line} / \${delta}" }
}

listen to manual-[:Invocations]-> fire \`Recap\`
`,
    },
    {
      construct: 'File.read/Text.chunks/pdf.render, Number.parse, @current_date and DateTime.at',
      status: 'runs',
      probe: `
import { \`@lf/pdf\` as pdf } from plugins
crm  = connect \`@lf/attio\` using acme

function \`Cut A Document\`(go: <manual-[:Invocation]->>) {
  go-[f:Files]-> {
    text   = File.read(f.File)
    pieces = Text.chunks(text ?? "", { size: 40000, overlap: 2000 })
    company = write crm-[:Companies]-> {
      unique by (\`Name\`)
      Name:          first(pieces) ?? "untitled"
      \`Team Size\` ?: Number.parse(first(pieces) ?? "")
    }
    write company-[:Files]-> {
      File: pdf.render(Text.join(pieces, "\\n"))
    }
    write company-[:Notes]-> {
      Title:   "Window"
      Content: "\${@current_date} / \${DateTime.at(@current_date, "00:00", "UTC")}"
    }
  }
}

listen to manual-[:Invocations]-> fire \`Cut A Document\`
`,
    },
    {
      construct: 'namespace members: Currency.*, Date.*, DateTime.at/toIso, Text.regexExtract/slug, Url.host, Number.format',
      status: 'runs',
      probe: `
inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme

function \`Intake\`(m: <inbox-[:Emails]->>) {
  today  = Date.today("Europe/Berlin")
  win    = DateTime.at(today, "07:00", "Europe/Berlin")
  ref    = Text.regexExtract(m.Subject, "(DEAL-\\\\d+)")
  amount = Currency.numberFromFigure(m.Body) ?? 0
  company = write crm-[:Companies]-> {
    unique by (\`Name\`)
    Name:        Text.slug(m.Subject)
    Description ?: Currency.codeFromFigure(m.Body)
    \`Team Size\` ?: amount
  }
  write company-[:Notes]-> {
    Title:   "Window"
    Content: "\${Date.parse(m.Subject) ?? Date.addDays(today, 7)} / \${Date.daysBetween(today, Date.addDays(today, 7))} / \${Date.format(today, "MMMM D, YYYY")} / \${DateTime.toIso(win)} / \${ref ?? ""} / \${Url.host(m.Body) ?? ""} / \${Number.format(amount, "compact") ?? ""} / \${Currency.formatFigure(amount, "EUR") ?? ""}"
  }
}
`,
    },
    {
      construct: 'the number functions from Gleam: Number.pow/max/min/modulo/trunc/sqrt/exp/log/product/looselyEquals/toBaseText/baseParse and the bitwise functions',
      status: 'runs',
      probe: `
inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme

function \`Intake\`(m: <inbox-[:Emails]->>) {
  n     = Number.trunc(Number.parse(m.Subject) ?? 0)
  size  = Number.max(Number.min(n, 1000), 1)
  bits  = Number.bitwiseOr(Number.bitwiseAnd(size, 255) ?? 0, Number.bitwiseShiftLeft(1, 8) ?? 0) ?? 0
  code  = Number.toBaseText(Number.bitwiseExclusiveOr(bits, Number.bitwiseNot(0) ?? 0) ?? 0, 16) ?? ""
  back  = Number.baseParse(code, 16) ?? Number.bitwiseShiftRight(bits, 1) ?? 0
  grown = (Number.pow(1.05, size) ?? 0) * Number.product([size, 2]) + (Number.modulo(back, 7) ?? 0)
  curve = (Number.sqrt(grown) ?? 0) + (Number.log(grown) ?? 0) + (Number.exp(1) ?? 0)
  write crm-[:Companies]-> {
    unique by (\`Name\`)
    Name:        Number.looselyEquals(curve, grown, 0.5) ? "even \${code}" : "curved \${code}"
    \`Team Size\`: size
  }
}
`,
    },
    {
      construct: 'the list functions from Gleam that never look inside a member: List.take/drop/rest/reverse/split/zip/strictZip/unzip/transpose/interleave/intersperse/window/windowBy2/sizedChunk/repeat/combinations/combinationPairs/permutations/flat/keyFind/keyFilter/keyPop/keySet',
      status: 'runs',
      probe: `
inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme

function \`Intake\`(m: <inbox-[:Emails]->>) {
  words  = Text.split(m.Subject, " ")
  paired = List.zip(List.take(words, 3), List.reverse(List.drop(words, 1)))
  firsts = List.unzip(paired)[0]
  rows   = List.transpose(List.sizedChunk(words, 2))
  runs   = List.window(words, 2)
  pairs  = List.windowBy2(words)
  halves = List.split(List.intersperse(words, "-"), 2)
  picks  = List.combinations(List.take(words, 4), 2)
  orders = List.permutations(List.take(words, 3))
  tags   = List.keySet([["a", 1]], "b", 2)
  found  = List.keyFind(tags, "b") ?? 0
  weight = count(List.keyFilter(tags, "a"))
  popped = List.keyPop(tags, "a") ?? [0, []]
  left   = count(popped[1])
  pieces = List.flat([List.interleave([words, firsts]), List.repeat("x", 2), List.rest(words) ?? [], List.combinationPairs(words)[0] ?? []])
  write crm-[:Companies]-> {
    unique by (\`Name\`)
    Name:        "\${Text.join(pieces, ",")} \${found}"
    \`Team Size\`: count(rows) + count(runs) + count(pairs) + count(halves[0]) +count(picks) + count(orders) + weight + left + count(List.strictZip(words, firsts) ?? [])
  }
}
`,
    },
    {
      construct: 'the text functions from Gleam, counted by what a person sees as one character: Text.startsWith/endsWith/replaceAll/trimStart/trimEnd/removePrefix/removeSuffix/crop/splitOnce/repeat/capitalise/first/last/slice/dropStart/dropEnd/padStart/padEnd/reverse/popGrapheme/toGraphemes/toCodePoints/fromCodePoint',
      status: 'runs',
      probe: `
inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme

function \`Intake\`(m: <inbox-[:Emails]->>) {
  subject = Text.trimEnd(Text.trimStart(m.Subject))
  topic   = Text.removeSuffix(Text.removePrefix(subject, "Re: "), "!")
  pair    = Text.splitOnce(topic, "=") ?? [topic, ""]
  head    = Text.popGrapheme(pair[0]) ?? ["", ""]
  code    = Text.fromCodePoint(Text.toCodePoints(Text.first(topic) ?? "-")) ?? ""
  shown   = Text.padStart(Text.slice(Text.capitalise(Text.crop(topic, "a")), 0, 8), 10, ".")
  tail    = Text.padEnd(Text.dropEnd(Text.dropStart(Text.reverse(topic), 1), 1), 4, "~")
  write crm-[:Companies]-> {
    unique by (\`Name\`)
    Name:        "\${Text.replaceAll(shown, ".", "-")} \${tail} \${head[0]}\${code}\${Text.last(topic) ?? ""} \${Text.repeat("*", 2)}"
    \`Team Size\`: Text.startsWith(subject, "Re:") || Text.endsWith(subject, "!") ? count(Text.toGraphemes(pair[1])) : Text.length(topic)
  }
}
`,
    },
    {
      construct: 'the list functions from Gleam that take a function: List.indexMap/indexFold/map2/mapFold/reduceRight/foldUntil/scan/takeWhile/dropWhile/splitWhile/chunk/flatMap, reduce with no start, and Number.range',
      status: 'runs',
      probe: `
inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme

function \`Intake\`(m: <inbox-[:Emails]->>) {
  words    = Text.split(m.Subject, " ")
  numbered = List.indexMap(words, (word, i) => "\${i}:\${word}")
  weighted = List.indexFold(words, (carried, word, i) => carried + i, 0)
  paired   = List.map2(words, numbered, (word, label) => "\${word}=\${label}")
  lengths  = List.mapFold(words, (total, word) => [total + Text.length(word), total], 0)
  backward = List.reduceRight(words, (text, word) => "\${text}\${word}", "")
  counted  = List.foldUntil(words, (total, word) => {
    return { value: total + 1, done: word == "!" }
  }, 0)
  running  = List.scan(words, (total, word) => total + Text.length(word), 0)
  long     = List.takeWhile(words, (word) => Text.length(word) > 2)
  rest     = List.dropWhile(words, (word) => Text.length(word) > 2)
  halves   = List.splitWhile(words, (word) => word != "-")
  runs     = List.chunk(words, (word) => Text.length(word))
  letters  = List.flatMap(words, (word) => Text.toGraphemes(word))
  longest  = reduce(words, (best, word) => Text.length(word) > Text.length(best) ? word : best) ?? ""
  steps    = Number.range(0, 3, (total, n) => total + n, 0)
  write crm-[:Companies]-> {
    unique by (\`Name\`)
    Name:        "\${Text.join(paired, ",")} \${backward} \${longest}"
    \`Team Size\`: weighted + lengths[0] + counted + count(running) + count(long) + count(rest) + count(halves[0]) + count(runs) + count(letters) + steps
  }
}
`,
    },
    {
      construct: 'the URL functions from Gleam: Url.parse/toText/origin/merge/pathSegments/parseQuery/queryToText/percentEncode/percentDecode',
      status: 'runs',
      probe: `
inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme

function \`Intake\`(m: <inbox-[:Emails]->>) {
  parts  = Url.parse(m.Subject) ?? { path: "" }
  query  = Url.parseQuery(parts.query ?? "") ?? []
  page   = Url.merge("https://acme.com/a/b", parts.path) ?? ""
  site   = Url.origin(page) ?? ""
  target = Url.toText({ scheme: "https", host: "acme.com", path: "/q", query: Url.queryToText(query) })
  encoded = Url.percentEncode(m.Subject)
  write crm-[:Companies]-> {
    unique by (\`Name\`)
    Name:        "\${site} \${target} \${Url.percentDecode(encoded) ?? ""}"
    \`Team Size\`: count(Url.pathSegments(parts.path)) + count(query) + (parts.port ?? 0)
  }
}
`,
    },
    {
      construct: 'choosing at random from the run seed: Number.random/List.shuffle/List.sample',
      status: 'runs',
      probe: `
inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme

function \`Intake\`(m: <inbox-[:Emails]->>) {
  roll    = Number.random(6) ?? 0
  order   = List.shuffle(["a", "b", "c"])
  picked  = List.sample([m.Subject, m.From], 1)
  write crm-[:Companies]-> {
    unique by (\`Name\`)
    Name:        "\${order[0] ?? ""} \${m.Subject}"
    \`Team Size\`: roll + count(picked)
  }
}
`,
    },
  ],
};
