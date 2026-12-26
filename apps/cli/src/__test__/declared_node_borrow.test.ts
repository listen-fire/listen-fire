// A field's type borrowed off a node the program declares, through the real
// tool: `<Ops.Name>` is the type of `Ops`'s `Name`, a nested node is an edge
// (`<N-[:M]->.Name>`, and its record type `<N-[:M]->>`), each spelling
// `listen-fire check` takes or refuses, each place a borrow is written, and
// at run an extraction field and a webhook's stated node typed by one.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { companies, lf, project, served } from './example';
import { lf as lfAsked, ok } from './interactive';
import { ACME_LLM_ANSWER, withModelsModule } from './models_module/project';

const REPO = resolve(__dirname, '../../../..');
process.env.LF_MODULES_DIR ??= join(REPO, 'modules');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');

const DECLARED = `crm = connect #acme_crm using acme

type Kind = <"A" | "B">

node Ops {
  Name: <text>
  Kind: <Kind>
}

node N {
  node M {
    Name: <text>
    Kind: <Kind>
  }
}
`;

/** The example project with its one program replaced by `body` after the declarations. */
function checked(body: string, prelude = DECLARED): { code: number; out: string } {
  const dir = project();
  if (body.includes('extractOne')) withModelsModule(dir);
  rmSync(join(dir, 'movements/companies.mvt'));
  writeFileSync(join(dir, 'movements/borrow.mvt'), `${prelude}\n${body}`);
  return lf(dir, 'check');
}

/** The CRM's companies with a `Kind` of the choices given, which a declared node's field may borrow. */
function withCompanyKind(dir: string, choices: string[]): void {
  const server = join(dir, 'externals/acme_crm/server.mjs');
  const source = readFileSync(server, 'utf8');
  const description = "{ fieldId: 'Description', displayName: 'Description', kind: 'string', writable: true, required: false },";
  assert.ok(source.includes(description), 'the CRM describes a company\'s Description');
  const kind = `{ fieldId: 'Kind', displayName: 'Kind', kind: 'enum', enumValues: ${JSON.stringify(choices)}, writable: true, required: false },`;
  writeFileSync(server, source.replace(description, `${description}\n    ${kind}`));
}

type Row = { written: string; body: string; refused?: string; says?: string[] };

const ROWS: Row[] = [
  { written: '<Ops.Name>', body: 's: <Ops.Name> = "x"\n' },
  { written: '<N-[:M]->.Name>', body: 's: <N-[:M]->.Name> = "x"\n' },
  { written: '<N-[:M]->> as a parameter', body: 'function f(p: <N-[:M]->>) {\n  return p.Name\n}\n' },
  { written: '<N-[:M]->> as a typed variable', body: 'function f(m: <N-[:M]->>) {\n  q: <N-[:M]->> = m\n  return q.Name\n}\n' },
  { written: '<N-[:M]->> in IS', body: 'function f(m: <N-[:M]->>) {\n  if (m is <N-[:M]->>) {\n    return m.Name\n  }\n  return "none"\n}\n' },
  { written: '<N-[m:M WHERE m.Name == "x"]->.Name>', body: 's: <N-[m:M WHERE m.Name == "x"]->.Name> = "x"\n' },
  { written: 'type T = <Ops>, then <T.Name>', body: 'type T = <Ops>\ns: <T.Name> = "x"\n' },
  { written: 'type D = <crm-[:Company]->>, then <D.Name>', body: 'type D = <crm-[:Company]->>\ns: <D.Name> = "x"\n' },
  { written: '<N.M.Name>', body: 's: <N.M.Name> = "x"\n', refused: 'MOV_PARSE', says: ['<N-[:M]->.'] },
  { written: '<N.M>', body: 's: <N.M> = "x"\n', refused: 'MOV_BORROW_UNKNOWN_FIELD', says: ['<N-[:M]->>', '<N-[:M]->.Name>'] },
  { written: '<Ops-[:Ops]->.Name>', body: 's: <Ops-[:Ops]->.Name> = "x"\n', refused: 'MOV_SHAPE_HOP_RETIRED', says: ['<Ops.Name>'] },
  { written: '<Ops-[:Ops]->>', body: 'function f(p: <Ops-[:Ops]->>) {\n  return 1\n}\n', refused: 'MOV_SHAPE_HOP_RETIRED', says: ['<Ops>'] },
  { written: '<N-[:Nope]->.Name>', body: 's: <N-[:Nope]->.Name> = "x"\n', refused: 'MOV_', says: ['Nope', 'M'] },
  { written: '<Ops.Nope>', body: 's: <Ops.Nope> = "x"\n', refused: 'MOV_BORROW_UNKNOWN_FIELD', says: ['Name, Kind'] },
  { written: '<crm.Company> in a node\'s field', body: 'node F {\n  Got: <crm.Company>\n}\n', refused: 'MOV_BORROW_MALFORMED', says: ['crm-[:Company]->'] },
  { written: '<x.Name>, x a value', body: 'function f(x: <crm-[:Company]->>) {\n  s: <x.Name> = "a"\n  return s\n}\n', refused: 'MOV_BORROW_UNKNOWN_GRAPH', says: ['record type'] },
];

for (const row of ROWS) {
  test(`listen-fire check: ${row.written} is ${row.refused === undefined ? 'taken' : 'refused'}`, () => {
    const run = checked(row.body);
    if (row.refused === undefined) return assert.equal(run.code, 0, run.out);
    assert.notEqual(run.code, 0, run.out);
    assert.match(run.out, new RegExp(` error ${row.refused}`), run.out);
    for (const said of row.says ?? []) assert.ok(run.out.includes(said), `says ${said}: ${run.out}`);
  });
}

test('listen-fire check: a nested node named like its parent leaves <P-[:P]->.Name> refused, naming both readings', () => {
  const run = checked('s: <P-[:P]->.Name> = "x"\n', 'node P {\n  Name: <text>\n  node P {\n    Name: <text>\n  }\n}\n');
  assert.notEqual(run.code, 0, run.out);
  assert.match(run.out, / error MOV_SHAPE_HOP_RETIRED /);
  assert.ok(run.out.includes('<P.Name>') && run.out.includes('nested node') && run.out.includes('rename'), run.out);
});

// Every place a borrowed type is written, each typed as the choices the node declares.
const PLACES: Array<{ place: string; body: (type: string) => string }> = [
  { place: 'a typed variable', body: (type) => `s: <${type}> = "Z"\n` },
  { place: 'a type', body: (type) => `type K = <${type}>\ns: <K> = "Z"\n` },
  { place: 'a node\'s field', body: (type) => `node F {\n  Got: <${type}>\n}\nfunction main(f: <F>) {\n  if (f.Got == "Z") {\n    return 1\n  }\n  return 0\n}\n` },
  { place: 'an extraction field', body: (type) => `node F {\n  Got: <${type}>\n}\nfunction main(t: <text>) {\n  if (extractOne([t], F)?.Got == "Z") {\n    return 1\n  }\n  return 0\n}\n` },
  { place: 'members(<…>)', body: (type) => `function main() {\n  return members(<${type}>)\n}\n` },
];

// `Kind` itself is the control: the same places, its own type written.
for (const type of ['Kind', 'Ops.Kind', 'N-[:M]->.Kind']) {
  for (const { place, body } of PLACES) {
    test(`listen-fire check: <${type}> in ${place} is the node's choices`, () => {
      const run = checked(body(type));
      if (place === 'members(<…>)') return assert.equal(run.code, 0, run.out);
      assert.notEqual(run.code, 0, run.out);
      assert.match(run.out, / error MOV_\w+ .*"Z"/, run.out);
      assert.ok(run.out.includes('"A"') && run.out.includes('"B"'), run.out);
      const taken = checked(body(type).replaceAll('"Z"', '"A"'));
      assert.equal(taken.code, 0, taken.out);
    });
  }
}

test('listen-fire check: a declared node\'s field borrowed from a connection lends the connection\'s choices, not text', () => {
  const dir = project();
  withCompanyKind(dir, ['Lead', 'Customer']);
  rmSync(join(dir, 'movements/companies.mvt'));
  const program = (value: string) => `crm = connect #acme_crm using acme\n\nnode Ops {\n  Kind: <crm-[:Company]->.Kind>\n}\n\ns: <Ops.Kind> = "${value}"\n`;
  writeFileSync(join(dir, 'movements/borrow.mvt'), program('Partner'));
  const refused = lf(dir, 'check');
  assert.notEqual(refused.code, 0, refused.out);
  assert.match(refused.out, / error MOV_\w+ .*"Partner"/, refused.out);
  assert.ok(refused.out.includes('"Lead"'), refused.out);
  writeFileSync(join(dir, 'movements/borrow.mvt'), program('Lead'));
  const taken = lf(dir, 'check');
  assert.equal(taken.code, 0, taken.out);
});

/** A project whose model answers ACME_LLM_ANSWER into an extraction field typed `<Ops.Kind>`, the CRM's Kind holding `choices`. */
function extractionProject(choices: string[]): string {
  const dir = project();
  withCompanyKind(dir, choices);
  withModelsModule(dir);
  rmSync(join(dir, 'movements/companies.mvt'));
  writeFileSync(
    join(dir, 'movements/named.mvt'),
    [
      'crm = connect #acme_crm using acme',
      '',
      'node Ops {',
      '  Kind: <crm-[:Company]->.Kind>',
      '}',
      '',
      'node Welcome {',
      '  Line: <Ops.Kind> "a welcome line"',
      '}',
      '',
      'function name_it(company: <crm-[:Company]->>) {',
      '  write crm-[:Company]-> { Name: extractOne([company.Name], Welcome)?.Line ?? "unnamed" }',
      '}',
      '',
      'listen to crm-[:Company]-> fire name_it',
      '',
    ].join('\n'),
  );
  return dir;
}

function lastRun(dir: string): string {
  const runs = lf(dir, 'runs', '--json');
  assert.equal(runs.code, 0, runs.out);
  const runId = (JSON.parse(runs.out) as { runs: Array<{ runId: string }> }).runs[0]?.runId ?? assert.fail(runs.out);
  const shown = lf(dir, 'runs', 'show', runId);
  assert.equal(shown.code, 0, shown.out);
  return shown.out;
}

test('listen-fire run: an extraction field typed <Ops.Kind> writes an answer among the choices and refuses one outside them', () => {
  const inside = extractionProject(['Lead', ACME_LLM_ANSWER]);
  const ran = lf(inside, 'run', '--event', 'events/company_created.json');
  assert.equal(ran.code, 0, ran.out);
  assert.ok(companies(inside).includes(ACME_LLM_ANSWER), `${companies(inside).join(', ')}\n${ran.out}\n${lastRun(inside)}`);

  const outside = extractionProject(['Lead', 'Customer']);
  const refused = lf(outside, 'run', '--event', 'events/company_created.json');
  const shown = lastRun(outside);
  assert.ok(!companies(outside).includes(ACME_LLM_ANSWER), `${companies(outside).join(', ')}\n${refused.out}\n${shown}`);
  assert.ok(`${refused.out}\n${shown}`.includes('Line'), `${refused.out}\n${shown}`);
});

const NESTED_TESTS = `crm = connect #acme_crm using acme

node N {
  node M {
    Name: <text>
  }
}

node Q {
  node M {
    Other: <text>
  }
}

function tested(company: <crm-[:Company]->>) {
  n = graph<N> { M: { Name: "fits" } }
  n-[m:M]-> {
    if (m is <N-[:M]->>) {
      write crm-[:Company]-> { Name: "built N's M: \${m.Name}" }
    }
    if (m is <N-[x:M WHERE x.Name == "fits"]->>) {
      write crm-[:Company]-> { Name: "built N's M named fits" }
    }
    if (m is <N-[x:M WHERE x.Name == "nope"]->>) {
      write crm-[:Company]-> { Name: "built N's M named nope" }
    }
  }
  q = graph<Q> { M: { Other: "misfit" } }
  q-[m:M]-> {
    if (m is <N-[:M]->>) {
      write crm-[:Company]-> { Name: "built Q's M" }
    }
  }
}

listen to crm-[:Company]-> fire tested
`;

test('listen-fire run: x is <N-[:M]->> runs its arm for a value that is N\'s nested M, and not for Q\'s M', () => {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  writeFileSync(join(dir, 'movements/nested.mvt'), NESTED_TESTS);
  const check = lf(dir, 'check');
  assert.equal(check.code, 0, check.out);
  const ran = lf(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(ran.code, 0, `${ran.out}\n${lastRun(dir)}`);
  const written = companies(dir);
  assert.ok(written.includes('built N\'s M: fits'), `${written.join(', ')}\n${lastRun(dir)}`);
  assert.ok(written.includes('built N\'s M named fits'), `${written.join(', ')}\n${lastRun(dir)}`);
  assert.ok(!written.includes('built N\'s M named nope'), written.join(', '));
  assert.ok(!written.includes('built Q\'s M'), written.join(', '));
});

const PAYMENTS = `import { acme_crm, webhook } from adapters
import { acme, FormsHook } from credentials

crm = connect acme_crm using acme
forms = connect webhook using FormsHook

node Ledger {
  node Entry {
    amount: <number>
  }
}

node Payment {
  id: <text>
  amount: <Ledger-[:Entry]->.amount>
}

function paid(e: <Payment>) {
  write crm-[:Company]-> { Name: "\${e.id} paid: \${e.amount}" }
}

listen to forms-[:Requests]-><Payment> fire paid
`;

test('listen-fire serve: a webhook\'s stated node with a field typed <Ledger-[:Entry]->.amount> runs a delivery that fits and runs nothing for one whose field is the wrong kind, naming it', async () => {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  writeFileSync(join(dir, 'movements/payments.mvt'), PAYMENTS);
  assert.match(await ok(lfAsked(dir, ['connect', '@lf/webhook', '--yes'], { answers: [] })), /installed @lf\/webhook as externals\/webhook/);
  assert.match(await ok(lfAsked(dir, ['credential', 'add', '--module', 'webhook', 'FormsHook'], { answers: ['none', '', '', '', ''] })), /added FormsHook/);
  const check = lf(dir, 'check');
  assert.equal(check.code, 0, check.out);
  const serving = await served(dir);
  try {
    const url = (await serving.waitFor(/^webhook FormsHook: /)).replace(/^webhook FormsHook: /, '');
    const post = (body: string) => fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body }).then(async (r) => ({ status: r.status, body: await r.text() }));
    const fits = await post('{"id":"pay_1","amount":1200}');
    assert.equal(fits.status, 202, fits.body);
    assert.deepEqual(companies(dir), ['pay_1 paid: 1200']);
    const misfit = await post('{"id":"pay_2","amount":"twelve"}');
    assert.equal(misfit.status, 202, misfit.body);
    await serving.waitFor(/is not a Payment \(`amount` is text, not a number\)/);
    assert.deepEqual(companies(dir), ['pay_1 paid: 1200'], 'the misfit ran nothing');
  } finally {
    await serving.stop();
  }
});
