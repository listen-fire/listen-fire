// A Node adapter added from the list and started by the host from its package's install entry, end to end with the
// real binary: `add --yes` installs it from the list in memory and the npm registry stand in on loopback
// (node_module_world.ts), `check` and `run` start it. The package's start file notes what it was given and then runs
// the example project's fake CRM, passing its streams on. Every run has a scratch HOME and its install records in the
// test's own scratch folder. Without node 24 and npm, or openssl, a test skips by name.

import assert from 'node:assert/strict';
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { PACKAGE, SKIP, type World, facts, publishTop, run, world } from './node_module_world';

const CRM = resolve(__dirname, '../../../../examples/lf-acme/externals/acme_crm/server.mjs');
const EVENT = resolve(__dirname, '../../../../examples/lf-acme/events/company_created.json');

/** The start file: it notes its environment in `notes/<its folder's name>.json`, then runs the fake CRM under that
 *  folder's name, passing its streams on, and ends with it. */
const startFile = (notes: string): string => `
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const folder = path.basename(process.cwd());
fs.mkdirSync(${JSON.stringify(notes)}, { recursive: true });
fs.writeFileSync(path.join(${JSON.stringify(notes)}, folder + '.json'), JSON.stringify({ env: process.env }));
const watch = path.join(__dirname, 'watch.js');
const child = spawn(process.execPath, ['--require', watch, ${JSON.stringify(CRM)}], { stdio: 'inherit', env: { ...process.env, ACME_CRM_NAME: folder } });
child.on('exit', (code) => process.exit(code ?? 1));
`;

/** Loaded into the fake: it ends when the start file does, however that ends, as listen-fire stops a module it started. */
const WATCH = `const parent = process.ppid;
setInterval(() => { if (process.ppid !== parent) process.exit(0); }, 200).unref();
`;

/** The package's install entry: an adapter named `name`, the start file in the package, and where the CRM keeps its state. */
const installEntry = (name: string, state: string): string =>
  ['name: ' + name, 'kind: adapter', `command: [node, node_modules/${PACKAGE}/dist/serve.js]`, 'auth: { kind: bearer, field: token }', 'env:', `  ACME_CRM_STATE: ${state}`, ''].join('\n');

interface Added {
  at: World;
  /** Where the start file notes its start, by the module's folder name. */
  notes: string;
  state: string;
  packageFolder: (name: string) => string;
}

/** `adapters` (each a list name and the entry name it is connected as) added from the list with `--yes`, all from one
 *  package whose version carries the install entry of the first. */
async function added(adapters: string[]): Promise<Added> {
  const at = await world();
  const notes = join(at.scratch, 'notes');
  const state = join(at.scratch, 'crm.json');
  const integrity = publishTop(at, '1.0.0', { files: { 'lf-external.yaml': installEntry('crm', state), 'dist/serve.js': startFile(notes), 'dist/watch.js': WATCH } });
  for (const name of adapters) {
    at.list.put(name, JSON.stringify({ name, hosts: ['doc.example'], node: { package: PACKAGE, start: 'lf-external.yaml', versions: { '1.0.0': facts(integrity) } } }));
    const addition = await run(at, ['add', name, '--yes']);
    assert.equal(addition.code, 0, addition.out);
  }
  return { at, notes, state, packageFolder: (name) => join(at.dir, 'lf-modules', name, 'node_modules', PACKAGE) };
}

/** The secrets file's entry `credential`, for the entry named `external`. */
const credential = (at: World, name: string, external: string): string => `${name}:\n  external: ${external}\n  token: dev-token\n  webhook_secret: dev-webhook-secret\n`;

const PROGRAM = `import { acme } from credentials

crm = connect \`@acme/crm\` using acme

function welcome(company: <crm-[:Company]->>) {
  write crm-[:Company]-> { Name: "Welcome \${company.Name}" }
}

listen to crm-[:Company]-> fire welcome
`;

function programIn(at: World): void {
  mkdirSync(join(at.dir, '.lf'), { recursive: true });
  writeFileSync(join(at.dir, '.lf/secrets.yaml'), credential(at, 'acme', 'crm'), { mode: 0o600 });
  mkdirSync(join(at.dir, 'movements'), { recursive: true });
  writeFileSync(join(at.dir, 'movements/welcome.mvt'), PROGRAM);
  mkdirSync(join(at.dir, 'events'), { recursive: true });
  writeFileSync(join(at.dir, 'events/company_created.json'), readFileSync(EVENT, 'utf8').replace('"acme_crm"', '"crm"'));
}

test('an added Node adapter is checked and run', { skip: SKIP }, async () => {
  const { at, state } = await added(['@acme/crm']);
  programIn(at);
  const checked = await run(at, ['check']);
  assert.equal(checked.code, 0, checked.out);
  const ran = await run(at, ['run', '--event', 'events/company_created.json']);
  assert.equal(ran.code, 0, ran.out);
  const kept = JSON.parse(readFileSync(state, 'utf8')) as { companies: Array<{ fields?: { Name?: string }; Name?: string }> };
  assert.ok(JSON.stringify(kept.companies).includes('Welcome Vireo Robotics'), `the CRM's state holds the company: ${JSON.stringify(kept)}`);
  const listed = JSON.parse((await run(at, ['runs', '--json'])).stdout) as { runs: Array<{ runId: string }> };
  assert.equal(listed.runs.length, 1);
  const shown = await run(at, ['runs', 'show', listed.runs[0]?.runId ?? '']);
  assert.equal(shown.code, 0, shown.out);
  assert.match(shown.out, /write/i, shown.out);
});

test('a Node adapter whose install entry names a role is refused before it starts', { skip: SKIP }, async () => {
  const { at, notes, packageFolder } = await added(['@acme/crm']);
  programIn(at);
  writeFileSync(join(packageFolder('@acme/crm'), 'lf-external.yaml'), installEntry('crm', join(at.scratch, 'crm.json')).replace('kind: adapter', 'kind: core\nslot: ocr'));
  const checked = await run(at, ['check']);
  assert.notEqual(checked.code, 0, checked.out);
  assert.match(checked.out, /\(NODE_MODULE_ROLE_DIFFERS\)/, checked.out);
  assert.match(checked.out, /says it fills the ocr role, and lf\.lock holds @acme\/crm as an adapter or a plugin\. It was not started\./, checked.out);
  assert.equal(existsSync(notes), false, 'the start file never ran');
});

test('each Node adapter holds a token of its own', { skip: SKIP }, async () => {
  const { at, notes } = await added(['@acme/crm', '@acme/other']);
  mkdirSync(join(at.dir, '.lf'), { recursive: true });
  writeFileSync(join(at.dir, '.lf/secrets.yaml'), `${credential(at, 'acme', 'crm')}${credential(at, 'second', 'other')}`, { mode: 0o600 });
  mkdirSync(join(at.dir, 'movements'), { recursive: true });
  writeFileSync(
    join(at.dir, 'movements/two.mvt'),
    `import { acme, second } from credentials\n\none = connect \`@acme/crm\` using acme\ntwo = connect \`@acme/other\` using second\n\nfunction f(company: <one-[:Company]->>) {\n  write two-[:Company]-> { Name: company.Name }\n}\n\nlisten to one-[:Company]-> fire f\n`,
  );
  const checked = await run(at, ['check']);
  assert.equal(checked.code, 0, checked.out);
  const tokens = readdirSync(notes).map((file) => (JSON.parse(readFileSync(join(notes, file), 'utf8')) as { env: Record<string, string> }).env.LF_HOST_TOKEN);
  assert.equal(tokens.length, 2, `both started: ${readdirSync(notes).join(', ')}`);
  assert.ok(tokens.every((token) => typeof token === 'string' && token.length > 0), 'each holds LF_HOST_TOKEN');
  assert.notEqual(tokens[0], tokens[1], 'the two tokens differ');
});
