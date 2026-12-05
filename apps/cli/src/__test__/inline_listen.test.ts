// A listen that declares its handler as a block, and `??`, through the real
// binary: `listen as "Greeting" to manual-[r:Invocations]-> fire greet { … }`
// checks clean, runs on `listen-fire run greet`, and the run shows what the
// block returned: the invocation's text read through its binder, and each
// Table's `Nick ?? Name` (Table A has a nick, Table B has none, so B falls
// back).

import assert from 'node:assert/strict';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf, project } from './example';

const REPO = resolve(__dirname, '../../../..');
process.env.LF_MODULES_DIR ??= join(REPO, 'modules');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');
const MODULE_KIT = join(REPO, 'packages/module-kit');

/** Tables `A` (Nick `Al`) and `B` (no Nick), each with a Name. */
const STORE_MODULE = `const { defineModule } = require(${JSON.stringify(join(MODULE_KIT, 'define.ts'))});
const field = (id, name) => ({ fieldId: id, displayName: name, kind: 'string', writable: false, required: false });
const types = {
  table: { typeId: 'table', displayName: 'Table', fields: [field('name', 'Name'), field('nick', 'Nick')], references: [] },
};
const tables = { A: { Name: 'Alpha', Nick: 'Al' }, B: { Name: 'Beta' } };
const position = (id) => ({ adapterType: 'store', recordType: 'Table', identity: { kind: 'stable', recordId: id, data: tables[id] } });
module.exports = defineModule({
  kind: 'adapter',
  name: 'store',
  credentials: [],
  protocolMinor: 6,
  manifest: { adapterType: 'store', displayName: 'Store', supportedTriggers: [], methods: [] },
  create: () => ({
    adapterType: 'store',
    supportedTriggers: [],
    runtimeCapabilities: () => ({ traversal: { incoming: false, edgeProperties: false }, resources: false }),
    listEntryPoints: async () => [{ typeId: 'table', displayName: 'Table', collectionName: 'Tables', readable: true, writable: false }],
    describe: async (typeId) => types[String(typeId).toLowerCase()] ?? null,
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async ({ position, fieldId }) => position.identity.data?.[fieldId] ?? null,
    getRelated: async ({ fieldId }) => (fieldId === 'Tables' ? Object.keys(tables).map((id) => ({ position: position(id) })) : []),
    createRecord: async () => { throw new Error('read-only'); },
    updateRecord: async () => { throw new Error('read-only'); },
    deleteRecord: async () => { throw new Error('read-only'); },
  }),
});
`;

const MOVEMENT = `import { store } from adapters

s = connect store

listen as "Greeting" to manual-[r:Invocations]-> fire greet {
  called = s-[t:Tables]-> {
    return t.Nick ?? t.Name ?? "nobody"
  }
  return { text: r.Text ?? "no text", called: called }
}
`;

function storeProject(movement: string): string {
  const dir = project();
  rmSync(join(dir, 'movements'), { recursive: true });
  mkdirSync(join(dir, 'movements'));
  mkdirSync(join(dir, 'externals/store'));
  writeFileSync(join(dir, 'externals/store/lf-external.yaml'), 'name: store\nmodule: ./store.ts\n');
  writeFileSync(join(dir, 'externals/store/store.ts'), STORE_MODULE);
  writeFileSync(join(dir, 'movements/greet.mvt'), movement);
  return dir;
}

function returned(dir: string, ran: { code: number; out: string }): unknown {
  assert.equal(ran.code, 0, ran.out);
  const runId = /^run (\S+) /m.exec(ran.out)?.[1] ?? '';
  assert.notEqual(runId, '', ran.out);
  const shown = lf(dir, 'runs', 'show', runId, '--json');
  assert.equal(shown.code, 0, shown.out);
  const { run } = JSON.parse(shown.out) as { run: { status: string; returned: { value: unknown } } };
  assert.equal(run.status, 'completed', shown.out);
  return run.returned.value;
}

test('a listen fires the block it declares, and ?? takes the first value there: checked clean, run, and shown', () => {
  const dir = storeProject(MOVEMENT);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, /1 file\(s\), 0 error\(s\)/);

  assert.deepEqual(returned(dir, lf(dir, 'run', 'greet', '--text', 'hello')), { text: 'hello', called: ['Al', 'Beta'] });
});

test('a block with no label runs by its name, a bare block is refused, and so is a wrong field on its binder', () => {
  const unlabelled = storeProject(MOVEMENT.replace('listen as "Greeting" to', 'listen to'));
  const checked = lf(unlabelled, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.deepEqual(returned(unlabelled, lf(unlabelled, 'run', 'greet', '--text', 'hi')), { text: 'hi', called: ['Al', 'Beta'] });

  const bare = storeProject(MOVEMENT.replace(' fire greet {', ' {'));
  const unparsed = lf(bare, 'check');
  assert.notEqual(unparsed.code, 0, unparsed.out);
  assert.match(unparsed.out, /fire Name \{ … \}/);

  const wrong = storeProject(MOVEMENT.replace('r.Text ??', 'r.Txt ??'));
  const refused = lf(wrong, 'check');
  assert.notEqual(refused.code, 0, refused.out);
  assert.match(refused.out, /Txt/);
});
