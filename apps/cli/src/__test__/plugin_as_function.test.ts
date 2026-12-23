// A plugin is declared and called exactly as a function is, through the real
// tool: `listen-fire check`, `run`, `resume`, `runs show` and `serve` against a
// plugin module made for this test (plugin_function_module/words.ts), which
// records every request it is handed in `asked.jsonl` beside it.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { companies, lf, project, served } from './example';

process.env.LF_INSTALL_RECORDS_DIR ??= mkdtempSync(join(tmpdir(), 'lf-plugin-function-records-'));

const WORDS = resolve(__dirname, 'plugin_function_module');
// A copy of the released 0.18.0 tool: named by the environment, else the one beside this checkout.
const RELEASED_0_18_0 = process.env.LF_RELEASED_0_18_0 ?? resolve(__dirname, '../../../../../listen-fire/target/debug/lf-release018b');
const EVENT = 'events/company_created.json';

const HEAD = 'import { `@acme/words` as words } from plugins\ncrm = connect #acme_crm using acme\n';
const LISTEN = '\nlisten to crm-[:Company]-> fire tag\n';

/** The twin of `words.initials`: the same signature, declared in the program. */
const TWIN = 'function twin(name: <text>, options?: <{ separator?: text }>): <text> {\n  return name\n}\n';

/** `body` runs in `tag`, which writes a company named by `name`; `before` holds the functions it uses. */
function tagging(options: { before?: string; body: string; name: string; twin?: boolean }): string {
  const { before = '', body, name, twin = true } = options;
  return `${HEAD}\n${twin ? TWIN : ''}${before}\nfunction tag(company: <crm-[:Company]->>) {\n${body}\n  write crm-[:Company]-> { Name: ${name} }\n}\n${LISTEN}`;
}

function withProgram(program: string): string {
  const dir = project();
  cpSync(WORDS, join(dir, 'externals/words'), { recursive: true });
  rmSync(join(dir, 'movements/companies.mvt'));
  writeFileSync(join(dir, 'movements/t.mvt'), program);
  return dir;
}

function asked(dir: string): unknown[] {
  const file = join(dir, 'externals/words/asked.jsonl');
  if (!existsSync(file)) return [];
  return readFileSync(file, 'utf8').split('\n').filter((line) => line !== '').map((line): unknown => JSON.parse(line));
}

function runId(out: string): string {
  return /^run (\S+) /m.exec(out)?.[1] ?? '';
}

function ran(dir: string): string {
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const run = lf(dir, 'run', '--event', EVENT);
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, / t:tag completed /, run.out);
  return run.out;
}

interface Diagnostic {
  code: string;
  message: string;
  line: number;
}

function diagnostics(dir: string): Diagnostic[] {
  const checked = lf(dir, 'check', '--json');
  const parsed: unknown = JSON.parse(checked.out);
  assert.ok(typeof parsed === 'object' && parsed !== null && 'diagnostics' in parsed && Array.isArray(parsed.diagnostics), checked.out);
  return parsed.diagnostics.map((d: { code: string; message: string; span: { line: number } }) => ({ code: d.code, message: d.message, line: d.span.line }));
}

// ---------------------------------------------------------------------------
// 1 and 7: the three ways to hand options, and what the module is sent.

test('a plugin is called by position with its options left out, written in place and held in a name; the module is sent only declared keys', () => {
  const dir = withProgram(
    tagging({
      body: [
        '  a = words.initials(company.Name)',
        '  b = words.initials(company.Name, { separator: "." })',
        '  o = { separator: "-" }',
        '  c = words.initials(company.Name, o)',
      ].join('\n'),
      name: '"${a} ${b} ${c}"',
    }),
  );
  ran(dir);
  assert.deepEqual(companies(dir), ['VR V.R V-R']);
  assert.deepEqual(asked(dir), [
    { name: 'Vireo Robotics' },
    { name: 'Vireo Robotics', separator: '.' },
    { name: 'Vireo Robotics', separator: '-' },
  ]);
});

test('an options record held in a name sends only the keys the plugin declares', () => {
  const dir = withProgram(
    tagging({
      body: '  o = { separator: "-", extra: "x" }\n  a = words.initials(company.Name, o)',
      name: 'a',
    }),
  );
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const run = lf(dir, 'run', '--event', EVENT);
  assert.equal(run.code, 0, run.out);
  assert.deepEqual(asked(dir), [{ name: 'Vireo Robotics', separator: '-' }]);
  assert.deepEqual(companies(dir), ['V-R']);
});

test('runs show lists the run of a plugin call as completed', () => {
  const dir = withProgram(tagging({ body: '  a = words.initials(company.Name)', name: 'a' }));
  const id = runId(ran(dir));
  const shown = lf(dir, 'runs', 'show', id, '--json');
  assert.equal(shown.code, 0, shown.out);
  const parsed: { run: { status: string; writes: number; trace: unknown[] } } = JSON.parse(shown.out);
  assert.equal(parsed.run.status, 'completed');
  assert.equal(parsed.run.writes, 1);
  assert.ok(parsed.run.trace.length > 0);
});

// ---------------------------------------------------------------------------
// 2: each wrong call is refused with the function's code and words.

const WRONG_CALLS: Array<{ call: string; codes: string[]; words: RegExp }> = [
  { call: '()', codes: ['MOV_CALL_ARITY', 'MOV_CALL_ARG_MISSING'], words: /takes 1 or 2 arguments \(the last, 'options', may be left out\), got 0/ },
  { call: '("a", {}, 3)', codes: ['MOV_CALL_ARITY'], words: /takes 1 or 2 arguments \(the last, 'options', may be left out\), got 3/ },
  { call: '(3)', codes: ['MOV_CALL_ARG_TYPE'], words: /expects text for 'name' \(argument 1\), but this argument is number/ },
  { call: '("a", { sepator: "." })', codes: ['MOV_CALL_ARG_TYPE'], words: /which has no key 'sepator' — did you mean 'separator'\?/ },
  { call: '("a", { separator: 3 })', codes: ['MOV_CALL_ARG_TYPE'], words: /its key 'separator' takes text, but the value given for it is number/ },
];

function told(call: string, callee: string, held: boolean): Diagnostic[] {
  const body = held ? `  f = ${callee}\n  x = f${call}` : `  x = ${callee}${call}`;
  const dir = withProgram(tagging({ body, name: '"x"' }));
  return diagnostics(dir).map((d) => ({ ...d, message: d.message.replaceAll(callee, 'NAME') }));
}

for (const { call, codes, words } of WRONG_CALLS) {
  test(`check refuses a plugin call ${call} with the function's code and words, as its twin function is`, () => {
    const plugin = told(call, 'words.initials', false);
    assert.deepEqual(plugin.map((d) => d.code), codes, JSON.stringify(plugin));
    assert.match(plugin[0].message, words);
    assert.deepEqual(plugin, told(call, 'twin', false));
  });

  test(`check refuses the same call ${call} through a name holding the plugin, as through a name holding its twin`, () => {
    const plugin = told(call, 'words.initials', true);
    assert.deepEqual(plugin.map((d) => d.code), codes, JSON.stringify(plugin));
    assert.deepEqual(plugin, told(call, 'twin', true));
  });
}

// ---------------------------------------------------------------------------
// 3: the five ways a plugin is a value.

const VALUE_WAYS: Array<{ way: string; before?: string; body: string; name: string; named: string; asked: unknown[] }> = [
  {
    way: 'bound to a name and called',
    body: '  f = words.initials\n  a = f(company.Name)\n  b = f(company.Name, { separator: "." })',
    name: '"${a} ${b}"',
    named: 'VR V.R',
    asked: [{ name: 'Vireo Robotics' }, { name: 'Vireo Robotics', separator: '.' }],
  },
  {
    way: 'handed to map',
    body: '  m = map(["Vireo Robotics", "Osprey Labs"], words.initials)',
    name: '"${m[0]} ${m[1]}"',
    named: 'VR OL',
    asked: [{ name: 'Vireo Robotics' }, { name: 'Osprey Labs' }],
  },
  {
    way: 'an arm of all',
    body: '  r = all(words.ping, () => "x")',
    name: '"${r[0]} ${r[1]}"',
    named: 'pong x',
    asked: [{}],
  },
  {
    way: 'handed to a function whose parameter is typed as a function',
    before: 'function use(g: <(n: <text>) => <text>>, s: <text>): <text> {\n  return g(s)\n}\n',
    body: '  u = use(words.initials, "Zed Co")',
    name: 'u',
    named: 'ZC',
    asked: [{ name: 'Zed Co' }],
  },
  {
    way: 'returned from a function and called',
    before: 'function pick(): <(n: <text>) => <text>> {\n  return words.initials\n}\n',
    body: '  p = pick()\n  v = p("Yak Co")',
    name: 'v',
    named: 'YC',
    asked: [{ name: 'Yak Co' }],
  },
];

for (const way of VALUE_WAYS) {
  test(`a plugin ${way.way} checks, runs and asks the module as a function would`, () => {
    const dir = withProgram(tagging(way));
    ran(dir);
    assert.deepEqual(companies(dir), [way.named]);
    assert.deepEqual(asked(dir), way.asked);
  });
}

/** Twins that call the plugin with what they were bound, so the module is asked what each twin was handed. */
const CALLING_TWINS =
  'function tinitials(name: <text>, options?: <{ separator?: text }>): <text> {\n  return words.initials(name, options)\n}\n' +
  'function tstamp(options?: <{ separator?: text }>): <text> {\n  return words.stamp(options)\n}\n';

const HANDED_AS_FUNCTION: Array<{ way: string; body: (initials: string, stamp: string) => string; name: string; named: string; asked: unknown[] }> = [
  {
    way: 'reduce, whose member stands in the options\' place',
    body: (initials) => `  r = reduce([{ separator: "." }], ${initials}, "Ada Lovelace")`,
    name: 'r',
    named: 'A.L',
    asked: [{ name: 'Ada Lovelace', separator: '.' }],
  },
  {
    way: 'map, over a plugin whose inputs are all optional',
    body: (_, stamp) => `  m = map([{ separator: "." }, { separator: "-" }], ${stamp})`,
    name: '"${m[0]} ${m[1]}"',
    named: 'stamp. stamp-',
    asked: [{ separator: '.' }, { separator: '-' }],
  },
];

for (const way of HANDED_AS_FUNCTION) {
  test(`a plugin handed to ${way.way} sends the module what its twin function is handed`, () => {
    const sent = (initials: string, stamp: string): { named: string[]; asked: unknown[] } => {
      const dir = withProgram(tagging({ before: CALLING_TWINS, body: way.body(initials, stamp), name: way.name }));
      ran(dir);
      return { named: companies(dir), asked: asked(dir) };
    };
    const plugin = sent('words.initials', 'words.stamp');
    assert.deepEqual(plugin, { named: [way.named], asked: way.asked });
    assert.deepEqual(sent('tinitials', 'tstamp'), plugin);
  });
}

// ---------------------------------------------------------------------------
// 4: a plugin held across a wait.

const HELD = tagging({
  body: '  f = words.initials\n  await sleep(1h)\n  v = f("Vireo Robotics")',
  name: 'v',
});

/** The scope chain of the parked run, as the store holds it. */
function parkedBindings(dir: string): Map<string, unknown> {
  const db = new DatabaseSync(join(dir, '.lf/state.db'));
  try {
    const found = new Map<string, unknown>();
    for (const row of db.prepare('select state from leaf').all()) {
      const state: unknown = JSON.parse(String(row.state));
      if (typeof state !== 'object' || state === null || !('scopeChain' in state) || !Array.isArray(state.scopeChain)) continue;
      for (const scope of state.scopeChain) {
        if (typeof scope !== 'object' || scope === null || !('bindings' in scope) || typeof scope.bindings !== 'object' || scope.bindings === null) continue;
        for (const [name, binding] of Object.entries(scope.bindings)) found.set(name, binding);
      }
    }
    return found;
  } finally {
    db.close();
  }
}

test('f = words.initials, a wait, then f("Vireo Robotics") parks, resumes and answers VR; the saved run holds the form 0.18.0 wrote plus the registered name', () => {
  const dir = withProgram(HELD);
  assert.equal(lf(dir, 'check').code, 0);
  const run = lf(dir, 'run', '--event', EVENT);
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, / t:tag parked /);
  const held = parkedBindings(dir).get('f');
  assert.ok(typeof held === 'object' && held !== null, JSON.stringify([...parkedBindings(dir).keys()]));
  assert.deepEqual({ ...held, declared: undefined }, { kind: 'opaque', what: 'a plugin', name: 'f', plugin: '@acme/words/initials', declared: undefined });
  const resumed = lf(dir, 'resume', runId(run.out));
  assert.equal(resumed.code, 0, resumed.out);
  assert.match(resumed.out, / t:tag completed /);
  assert.deepEqual(companies(dir), ['VR']);
  assert.deepEqual(asked(dir), [{ name: 'Vireo Robotics' }]);
});

test('a run parked by this tool before a plain plugin call is resumed to completion by the released 0.18.0 tool', (t) => {
  if (!existsSync(RELEASED_0_18_0)) {
    t.skip(`the released 0.18.0 tool is not at ${RELEASED_0_18_0}`);
    return;
  }
  const dir = withProgram(
    // No twin: the released tool cannot read an optional parameter, so the program holds nothing new.
    tagging({ body: '  await sleep(1h)\n  v = words.initials("Vireo Robotics")', name: 'v', twin: false }),
  );
  assert.equal(lf(dir, 'check').code, 0);
  const run = lf(dir, 'run', '--event', EVENT);
  assert.match(run.out, / t:tag parked /, run.out);
  const resumed = spawnSync(RELEASED_0_18_0, ['resume', runId(run.out)], { cwd: dir, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1' } });
  const out = `${resumed.stdout}${resumed.stderr}`;
  assert.equal(resumed.status, 0, out);
  assert.match(out, / t:tag completed /, out);
  assert.deepEqual(companies(dir), ['VR']);
});

// ---------------------------------------------------------------------------
// 5: a function with an optional last parameter.

const GREET = 'function greet(name: <text>, punct?: <text>): <text> {\n  return "${name}${punct ?? "!"}"\n}\n';

test('a function with an optional last parameter is called with and without it, and is a list operation\'s function', () => {
  const dir = withProgram(
    tagging({
      before: GREET,
      body: '  a = greet("a")\n  b = greet("b", "?")\n  m = map(["x", "y"], greet)',
      name: '"${a} ${b} ${m[0]} ${m[1]}"',
    }),
  );
  ran(dir);
  assert.deepEqual(companies(dir), ['a! b? x! y!']);
});

test('a function with an optional last parameter is fired with and without it, and each fired run takes the call as written', async () => {
  const dir = withProgram(
    `${HEAD}
function note(name: <text>, tail?: <text>) {
  write crm-[:Note]-> { Text: "note \${name} \${tail ?? "none"}", Company: "c" }
}

function tag(company: <crm-[:Company]->>) {
  fire note("n1")
  fire note("n2", "t")
}
${LISTEN}`,
  );
  assert.equal(lf(dir, 'check').code, 0);
  const serving = await served(dir);
  try {
    const port = Number(readFileSync(join(dir, '.lf/externals/acme_crm/port'), 'utf8'));
    const posted = await fetch(`http://127.0.0.1:${port}/dev/companies`, { method: 'POST', body: JSON.stringify({ Name: 'Osprey' }) });
    assert.equal(posted.status, 200, await posted.text());
    await serving.waitFor(/ t:tag completed/);
    await serving.waitFor(/ t:note \(fired by \S+\) completed/);
    const notes = (): string[] => {
      const state: { notes: Array<{ Text: string }> } = JSON.parse(readFileSync(join(dir, '.lf/externals/acme_crm/state.json'), 'utf8'));
      return state.notes.map((n) => n.Text).sort();
    };
    for (let waited = 0; notes().length < 2 && waited < 20_000; waited += 100) await new Promise((done) => setTimeout(done, 100));
    assert.deepEqual(notes(), ['note n1 none', 'note n2 t']);
  } finally {
    await serving.stop();
  }
});

test('a function called with too few required arguments is refused by check', () => {
  const dir = withProgram(tagging({ before: GREET, body: '  a = greet()', name: 'a' }));
  assert.deepEqual(diagnostics(dir).map((d) => d.code), ['MOV_CALL_ARITY', 'MOV_CALL_ARG_MISSING']);
});

// ---------------------------------------------------------------------------
// 6: check --functions marks a parameter that may be left out.

test('check --functions prints name? for a parameter that may be left out, and --json carries optional only there', () => {
  const dir = withProgram(
    tagging({
      before: `${GREET}function mixed(a: <text>, b: <text>, c?: <number>) {\n  write crm-[:Company]-> { Name: a }\n}\n`,
      body: '  a = greet("a")',
      name: 'a',
    }),
  );
  const text = lf(dir, 'check', '--functions');
  assert.equal(text.code, 0, text.out);
  assert.match(text.out, /greet\(name: text, punct\?: text\) -> text/);
  assert.match(text.out, /mixed\(a: text, b: text, c\?: number\)/);
  assert.match(text.out, /tag\(company: crm-\[:Company\]->\)/);
  assert.doesNotMatch(text.out, /\bname\?|\ba\?|\bb\?|\bcompany\?/);

  const json = lf(dir, 'check', '--functions', '--json');
  const parsed: { functions: Array<{ name: string; parameters: Array<{ name: string; optional?: boolean }> }> } = JSON.parse(json.out);
  const marked = parsed.functions.flatMap((f) => f.parameters.filter((p) => 'optional' in p).map((p) => `${f.name}.${p.name}=${p.optional}`));
  assert.deepEqual(marked, ['twin.options=true', 'greet.punct=true', 'mixed.c=true']);
});
