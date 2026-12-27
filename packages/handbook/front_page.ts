// The front page — the one page an authoring agent on the automations
// connector reads. It is not a lesson in the language: an agent already writes
// TypeScript, so the page names only the places that prior pulls the wrong
// way, then the few ideas TypeScript has no word for, then the build loop.
// Everything else (a built-in's signature, a system's behaviour, a recipe) is
// looked up on demand through the language search.
//
// Every example on the page is the probe the tests hand to the Rust engine's
// own check (the parse and the checker a run passes before it executes): the
// shown text and the checked text are one string, so the page cannot teach
// something that does not compile.
//
// Plan: plans/functional-extract-2026-10-02/3_docs_and_evals.md.

import type { EngineClaim } from './types';

/** One addressable entry: `front#<anchor>` reads it alone. */
export interface FrontEntry {
  anchor: string;
  title: string;
  text: string;
  /** Shown under the text, and checked. */
  example?: FrontExample;
}

/**
 * How an example becomes a whole program: a `body` sits inside a function
 * that receives an email; a `program` stands at the top level (declarations,
 * listeners). Either way the shared prelude constructs the systems it names.
 * A `file` is a whole program as shown, imports and all — the one way the page
 * can show the lines every other example takes for granted.
 */
export type FrontExample = { body: string } | { program: string } | { file: string };

/** The text an example shows. */
export function exampleText(example: FrontExample): string {
  if ('body' in example) return example.body;
  if ('program' in example) return example.program;
  return example.file;
}

const PRELUDE = `inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme
chat  = connect \`@lf/slack\` using team_chat
`;

/** Where a TypeScript habit is wrong here. Each claim was tried against the
 *  parser and checker when written; the examples stay checked by the tests. */
export const TS_EXCEPT: readonly FrontEntry[] = [
  {
    anchor: 'statements',
    title: 'Statements',
    text: 'Comments start with `#`; no semicolons. A name is bound once, `name = value`, with no `let` or `const`. Never names: `all`, `and`, `await`, `callback`, `contains`, `delete`, `edge`, `else`, `end`, `exists`, `export`, `extract`, `fail`, `false`, `fire`, `function`, `if`, `import`, `in`, `link`, `listen`, `movement`, `not`, `null`, `or`, `refresh`, `return`, `shape`, `then`, `true`, `unlink`, `write`, or core words and namespaces (`count`, `Text`).',
  },
  {
    anchor: 'operators',
    title: 'Operators',
    text: '`==` compares and never converts (no `===`). A value is chosen with `c ? a : b` (`if` is a statement) and conditions join with `&&`, `||`, `!`. Inside a walk\'s brackets a test reads like SQL: `AND`, `OR`, `NOT`, `IN`.',
    example: { body: 'kind = !(m.From == "") && m.From != "" ? 1 : 2' },
  },
  {
    anchor: 'strings-and-names',
    title: 'Strings and names',
    text: 'Strings are `"…"`, interpolating `${…}`. Backticks are not strings: they quote a name with spaces. `+` only adds numbers.',
    example: { body: 'line = "From ${m.From}: ${m.`Plain Body`}"' },
  },
  {
    anchor: 'types',
    title: 'Types',
    text: 'A type wears angle brackets: `<text>`, `<number>`, `<date>`, `<Lead>`, `<inbox-[:Emails]->>`. A closure parameter needs one unless a built-in supplies it: `(n: <number>) => n * 2`.',
  },
  {
    anchor: 'functions-not-methods',
    title: 'Functions, not methods',
    text: 'No methods: a dot reads a field, or a namespace\'s function (`Text.upper(s)`). Core functions are unqualified (`map`, `count`, `first`, `only`).',
  },
  {
    anchor: 'calls',
    title: 'Calls',
    text: 'Arguments go by position, settings last: `map(xs, (x) => …, { concurrency: 2 })`.',
  },
  {
    anchor: 'no-loops',
    title: 'No loops',
    text: 'No `for` or `while`. A block after a path runs once per record reached, and collects what it `return`s. `map`, `filter` and `reduce` iterate lists.',
    example: { body: 'names = m-[a:Attachments]-> { return a.Name }' },
  },
  {
    anchor: 'maybe-absent',
    title: 'Absent, not undefined',
    text: 'No `undefined`. What may be missing (`first`, `only`, `xs[i]`, `extractOne`, a named `match`) is `T | absent`. `x?.F` reads through it, absent when `x` is; `x.F` and arithmetic are refused until narrowed: `if (x == null) { fail("…") }`, `x ?? fallback`, `Field ?: x`.',
    example: {
      body: 'co = only(crm-[c:Companies WHERE c.Name == m.Subject]->)\nif (co == null) { fail("no company ${m.Subject}") }',
    },
  },
  {
    anchor: 'errors-and-return',
    title: 'Errors and return',
    text: '`fail("reason")` fails the run; no `throw` or `try`. `return` always hands back a value.',
  },
  {
    anchor: 'immutable-values',
    title: 'Only the graph changes',
    text: 'Values never change; build a record with `graph<Shape> { … }`. Systems change only via `write`, `link`, `unlink`, `delete`.',
  },
  {
    anchor: 'await',
    title: 'Await',
    text: '`await` starts a statement, never inside an expression: `press = await msg-[:Interactions]->`.',
  },
];

/** The ideas with no TypeScript analogue — a few lines each, then search. */
export const CONCEPTS: readonly FrontEntry[] = [
  {
    anchor: 'systems',
    title: 'Connect each system once',
    text: 'Connect a system once, naming its adapter and the stored connection it signs in with (``gh = connect `@lf/github` using my_github``); neither is imported. A record that may be missing is tested before it is read. A channel found by name takes its post inside its block.',
    example: {
      file: 'gh = connect `@lf/github` using my_github\nmail = connect `@lf/gmail` using team_mail\nchat = connect `@lf/slack` using team_chat\n\nlisten to gh-[n:Notifications WHERE n.Reason == "assign"]-> fire Assigned {\n  issue = n-[:Issue]->\n  if (issue == null) { fail("not an issue") }\n  write mail-[:Messages]-> { To: ["ops@example.com"], Subject: "Assigned", Body: issue.Title }\n  chat-[ch:Channels WHERE ch.Name == "general"]-> {\n    write ch-[:Messages]-> { Message: issue.Title }\n  }\n}',
    },
  },
  {
    anchor: 'graph-and-paths',
    title: 'Systems are graphs; paths are values',
    text: '`crm-[:Companies]->` is a path to its records; `-[c:Companies WHERE c.Name == n]->` filters the hop. A `listen` runs `fire Name {…}` per record it lands on, as the last hop\'s alias (`n`). A `function` fired by name types its parameter by record type (`<gh-[:Notification]->>`).',
  },
  {
    anchor: 'identity',
    title: 'A write creates or updates, by identity',
    text: '`unique by (…)` names the fields that make it the same record, so a repeat updates. Match a strong key first, then a fuzzy name as a second `unique by` line (lines are OR). A line missing its key is skipped; never skip the record. Write related records off the parent\'s handle. `-[:@old]->` is the record a write found, none if it created one.',
    example: {
      body: 'co = write crm-[:Companies]-> { unique by (Name), Name: m.Subject }\nwrite co-[:Team]-> {\n  unique by (Email)\n  unique by (FUZZY Name)\n  Email: m.From\n  Name: m.From\n}',
    },
  },
  {
    anchor: 'extraction',
    title: 'Extraction is a function backed by a model',
    text: 'A `node` declaration is a type and a schema; its descriptions are the model\'s instructions. `extract(content, Shape, settings)` returns a list, `extractOne` one record or absent.',
    example: {
      program: 'node Company: "the company this email is about" {\n  Name: <text> "its name"\n}\nfunction `File Company`(m: <inbox-[:Emails]->>) {\n  co = extractOne([m.Body, m.Subject], Company)\n  if (co == null) { fail("no company") }\n}',
    },
  },
  {
    anchor: 'runs',
    title: 'Runs: waiting, cost',
    text: 'A run parks at each `await`; `race` and `all` combine waits. Its cost cap pauses it.',
    example: {
      program: 'function `Confirm`(m: <chat-[:Message]->>) {\n  msg = write m-[:Replies]-> { Message: "Log?", Buttons: [{ Text: "Log", Value: "log" }] }\n  r = race(\n    () => {\n      press = await msg-[:Interactions]->\n      return press.At\n    },\n    () => { await sleep(2d) },\n  )\n  if (r[0] == null) { fail("unanswered") }\n}',
    },
  },
];

/** Agent-facing, so it names the tools: the `listen-fire` commands first, then the platform's spelling of each. */
export const BUILD_LOOP = `### build-loop

\`listen-fire check\`, \`listen-fire run\`, \`listen-fire runs show\`; on the platform: getStarted, saveAutomation (checks first; saves nothing with errors), runAutomation, checkRun. Unsure how to write something? \`listen-fire example <words>\` (showExample). No chapters: searchLanguage answers lookups, describeConnection details one system. Batch calls.`;

function renderExample(example: FrontExample): string {
  return `\n\`\`\`\n${exampleText(example)}\n\`\`\``;
}

function renderBullet(entry: FrontEntry): string {
  const example = entry.example ? renderExample(entry.example).replace(/\n/g, '\n  ') : '';
  return `- **${entry.title}.** ${entry.text}${example}`;
}

function renderConcept(entry: FrontEntry): string {
  return `### ${entry.anchor} — ${entry.title}\n\n${entry.text}${entry.example ? `\n${renderExample(entry.example)}` : ''}`;
}

/** The front page, as the automations connector serves it. */
export function renderFrontPage(): string {
  return [
    '## Writing automations: it is TypeScript, except…',
    'An automation is a program run when an event arrives.',
    '### ts-except',
    TS_EXCEPT.map(renderBullet).join('\n'),
    ...CONCEPTS.map(renderConcept),
    BUILD_LOOP,
  ].join('\n\n');
}

/** Every anchor the page answers to, entry by entry. */
export function frontEntries(): readonly FrontEntry[] {
  return [...TS_EXCEPT, ...CONCEPTS];
}

/**
 * One entry of the page by its anchor — `front#maybe-absent` — so a diagnostic
 * pointing here costs one entry, not the page. `ts-except` and `build-loop`
 * answer with their whole section.
 */
export function frontSection(anchor: string): { ok: true; content: string } | { ok: false; error: string } {
  const wanted = anchor.trim().toLowerCase();
  if (wanted === 'ts-except') return { ok: true, content: `### ts-except\n\n${TS_EXCEPT.map(renderBullet).join('\n')}` };
  if (wanted === 'build-loop') return { ok: true, content: BUILD_LOOP };
  const bullet = TS_EXCEPT.find((e) => e.anchor === wanted);
  if (bullet) return { ok: true, content: renderBullet(bullet) };
  const concept = CONCEPTS.find((e) => e.anchor === wanted);
  if (concept) return { ok: true, content: renderConcept(concept) };
  const anchors = ['ts-except', ...frontEntries().map((e) => e.anchor), 'build-loop'];
  return { ok: false, error: `No section "${anchor}" on the front page. Sections: ${anchors.join(', ')}.` };
}

/** The whole program an example stands for. */
export function exampleProgram(example: FrontExample): string {
  if ('file' in example) return `${example.file}\n`;
  if ('program' in example) return `${PRELUDE}\n${example.program}\n`;
  const body = example.body
    .split('\n')
    .map((line) => `  ${line}`)
    .join('\n');
  return `${PRELUDE}\nfunction \`Probe\`(m: <inbox-[:Emails]->>) {\n${body}\n}\n`;
}

/** The page's examples as claims the handbook's lockstep and checker tests hold. */
export function frontPageClaims(): EngineClaim[] {
  return frontEntries().flatMap((entry) =>
    entry.example
      ? [{ construct: `front page: ${entry.anchor}`, status: 'runs' as const, probe: exampleProgram(entry.example) }]
      : [],
  );
}
