// The parts built into listen-fire are named role=@builtin/name: lf.yaml's
// `core:` gives the role as the key and the name as the value, a secrets entry
// records the written form, and a name a built in part had before 0.18 is
// refused with its new one wherever it is met, never read with its new meaning.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { appendFileSync, existsSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { join } from 'node:path';
import { project } from './example';
import { lf } from './interactive';
import { serveSecretsModule } from './secrets_module/serve';
import { withModelsModule } from './models_module/project';
import { withAnthropicModels } from './role_module';

const EVENT = 'events/company_created.json';

const lfIn = (at: { dir: string; env: Record<string, string> }, args: string[]) => lf(at.dir, args, { env: at.env }).done;

test('lf.yaml naming a built in part by its old name is refused with the new one', async () => {
  const dir = project();
  appendFileSync(join(dir, 'lf.yaml'), 'core:\n  store: "@lf/postgres-store"\n');
  const checked = await lf(dir, ['check']).done;
  assert.equal(checked.code, 1, checked.out);
  const at = join(realpathSync(dir), 'lf.yaml');
  assert.ok(
    checked.out.includes(
      `${at}: core.store: "@lf/postgres-store" was the name of the built in store part before listen-fire 0.18. It is now store=@builtin/postgres: write core: { store: "@builtin/postgres" }. (BUILTIN_NAME_RETIRED)`,
    ),
    checked.out,
  );
});

// The release before 0.18 bundled the Node judge, so a project named it without installing anything.
for (const old of ['@listen-fire/judge-llm', '@lf/judge-llm']) {
  test(`lf.yaml naming the Node judge ${old} of the old bundle is refused, by check and by run, with the two steps that replace it`, async () => {
    const dir = project();
    appendFileSync(join(dir, 'lf.yaml'), `core:\n  judge: "${old}"\n`);
    const at = join(realpathSync(dir), 'lf.yaml');
    const refusal = `${at}: core.judge: "${old}" was the Node judge the release bundled before listen-fire 0.18, and the release no longer bundles it. Its replacement is an installed module: run listen-fire add judge=@lf/model, then write core: { judge: "@lf/model" }. (MODULE_NOT_INSTALLED)`;
    const checked = await lf(dir, ['check']).done;
    assert.equal(checked.code, 1, checked.out);
    assert.ok(checked.out.includes(refusal), checked.out);
    const run = await lf(dir, ['run', '--event', EVENT]).done;
    assert.equal(run.code, 1, run.out);
    assert.ok(run.out.includes(refusal), run.out);
  });
}

test('lf.yaml naming the SQLite store by its new name checks and runs', async () => {
  const dir = project();
  appendFileSync(join(dir, 'lf.yaml'), 'core:\n  store: "@builtin/sqlite"\n');
  const checked = await lf(dir, ['check']).done;
  assert.equal(checked.code, 0, checked.out);
  const run = await lf(dir, ['run', '--event', EVENT]).done;
  assert.equal(run.code, 0, run.out);
  assert.ok(existsSync(join(dir, '.lf/state.db')), run.out);
});

// What 0.17 wrote for the Anthropic client listen-fire had built in: `core: { models: "@lf/anthropic" }`
// and the secrets entry `anthropic`. The client is now the installed module models=@lf/anthropic.
const EXTRACTING = [
  'import { acme_crm } from adapters',
  'import { acme } from credentials',
  '',
  'crm = connect acme_crm using acme',
  '',
  'node Welcome: "a welcome for a company" {',
  '  Line: <text> "one friendly line welcoming the company, by name"',
  '}',
  '',
  'function name_it(company: <crm-[:Company]->>) {',
  '  write crm-[:Company]-> { Name: extractOne([company.Name], Welcome)?.Line ?? "unnamed" }',
  '}',
  '',
  'listen to crm-[:Company]-> fire name_it',
  '',
].join('\n');

const CLIENT_ENTRY_OF_0_17 =
  'the secrets entry "anthropic" names @lf/anthropic, the Anthropic client listen-fire had built in before 0.18. It is now the installed module models=@lf/anthropic, whose settings are the entry "models_anthropic": run listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic, write core: { models: "@lf/anthropic" }, and remove the entry "anthropic" (in the environment, LF_SECRET__ANTHROPIC__API_KEY is now LF_SECRET__MODELS_ANTHROPIC__API_KEY with LF_SECRET__MODELS_ANTHROPIC__MODULE=models=@lf/anthropic, and LF_SECRET__ANTHROPIC__BASE_URL is now LF_SECRET__MODELS_ANTHROPIC__BASE_URL_OVERRIDE). (BUILTIN_NAME_RETIRED)';

test('lf.yaml naming the models module @lf/anthropic before it is added is told to add it, then connect it', async () => {
  const dir = project();
  appendFileSync(join(dir, 'lf.yaml'), 'core:\n  models: "@lf/anthropic"\n');
  const checked = await lf(dir, ['check']).done;
  assert.equal(checked.code, 1, checked.out);
  assert.ok(checked.out.includes('core.models: "@lf/anthropic" is not built in (the built in models parts: none), not installed as models=@lf/anthropic'), checked.out);
  assert.ok(checked.out.includes('To install it: listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic'), checked.out);
  assert.ok(!checked.out.includes('BUILTIN_NAME_RETIRED'), checked.out);
});

test('lf.yaml naming the models part by its 0.18 built in name is told it is not built in', async () => {
  const dir = project();
  appendFileSync(join(dir, 'lf.yaml'), 'core:\n  models: "@builtin/anthropic"\n');
  const checked = await lf(dir, ['check']).done;
  assert.equal(checked.code, 1, checked.out);
  assert.ok(checked.out.includes('core.models: "@builtin/anthropic" is not built in (the built in models parts: none)'), checked.out);
});

// A fake Anthropic Messages API that counts the requests it is sent.
async function fakeAnthropic(): Promise<{ url: string; requests: () => number; close: () => void }> {
  let requests = 0;
  const reply = JSON.stringify({ record: { Line: { value: 'Welcome, Vireo Robotics', evidence: { item: 0, quote: 'Vireo Robotics' } } } });
  const server = createServer((req, res) => {
    req.resume();
    req.on('end', () => {
      requests += 1;
      const events: Array<[string, object]> = [
        ['message_start', { type: 'message_start', message: { id: 'msg_1', type: 'message', role: 'assistant', model: 'fake', content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 10, output_tokens: 0 } } }],
        ['content_block_start', { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } }],
        ['content_block_delta', { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: reply } }],
        ['content_block_stop', { type: 'content_block_stop', index: 0 }],
        ['message_delta', { type: 'message_delta', delta: { stop_reason: 'end_turn', stop_sequence: null }, usage: { output_tokens: 8 } }],
        ['message_stop', { type: 'message_stop' }],
      ];
      res.writeHead(200, { 'content-type': 'text/event-stream' });
      res.end(events.map(([name, data]) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`).join(''));
    });
  });
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
  const { port } = server.address() as AddressInfo;
  return { url: `http://127.0.0.1:${port}`, requests: () => requests, close: () => server.close() };
}

test('the secrets entry of 0.17 is refused, and the module reaches Anthropic once its entry has the new name', async () => {
  const fake = await fakeAnthropic();
  try {
    // A run takes its arrival even when it fails, so each run gets a project of its own.
    const extracting = async (entry: string) => {
      const at = await withAnthropicModels(project(), { connect: false });
      writeFileSync(join(at.dir, 'movements/named.mvt'), EXTRACTING);
      appendFileSync(join(at.dir, '.lf/secrets.yaml'), `\n${entry}`);
      return at;
    };
    const old = await extracting(`anthropic:\n  external: "@lf/anthropic"\n  api_key: k\n  base_url: ${fake.url}\n`);
    try {
      const refused = await lfIn(old, ['run', '--event', EVENT]);
      assert.ok(refused.out.includes(CLIENT_ENTRY_OF_0_17), refused.out);
      assert.equal(fake.requests(), 0, 'nothing reached Anthropic');
    } finally {
      await old.close();
    }

    const renamed = await extracting(`models_anthropic:\n  module: models=@lf/anthropic\n  api_key: k\n  base_url_override: ${fake.url}\n`);
    try {
      const run = await lfIn(renamed, ['run', '--event', EVENT]);
      assert.equal(run.code, 0, run.out);
      assert.equal(fake.requests(), 1, run.out);
    } finally {
      await renamed.close();
    }
  } finally {
    fake.close();
  }
});

test('connect of the installed models module keeps its entry under models_anthropic and lists it as set up under its written form', async () => {
  const at = await withAnthropicModels(project(), { connect: false });
  try {
    const before = await at.run('connect');
    assert.equal(before.code, 0, before.out);
    assert.match(before.out, /^models=@lf\/anthropic .*not set up \(listen-fire connect models=@lf\/anthropic\)$/m);

    const connected = await at.run('connect', 'models=@lf/anthropic', '--yes', '--setting', 'api_key=sk-test');
    assert.equal(connected.code, 0, connected.out);
    assert.match(readFileSync(join(at.dir, '.lf/secrets.yaml'), 'utf8'), /\nmodels_anthropic:\n(?: {2}.*\n)* {2}module: models=@lf\/anthropic\n/);

    const after = await at.run('connect');
    assert.match(after.out, /^models=@lf\/anthropic .*set up \(listen-fire connect models=@lf\/anthropic\)$/m);
    assert.doesNotMatch(after.out, /^models=@lf\/anthropic .*not set up/m);
  } finally {
    await at.close();
  }
});

test('the secrets entry of 0.17 for the Anthropic client is refused by check and before any run, naming the new entry and the commands', async () => {
  for (const field of ['external', 'module']) {
    const dir = project();
    writeFileSync(join(dir, 'movements/named.mvt'), EXTRACTING);
    appendFileSync(join(dir, '.lf/secrets.yaml'), `\nanthropic:\n  ${field}: "@lf/anthropic"\n  api_key: k\n`);
    const checked = await lf(dir, ['check']).done;
    assert.equal(checked.code, 1, `${field}: ${checked.out}`);
    assert.ok(checked.out.includes(CLIENT_ENTRY_OF_0_17), `${field}: ${checked.out}`);
    assert.ok(!checked.out.includes('MODELS_ROLE_EMPTY'), `the old entry is named in place of the empty role: ${checked.out}`);
    const run = await lf(dir, ['run', '--event', EVENT]).done;
    assert.notEqual(run.code, 0, run.out);
    assert.ok(run.out.includes(CLIENT_ENTRY_OF_0_17), run.out);
    assert.doesNotMatch(run.out, /^run \S+/m, 'no run started');
  }
});

test('the secrets entry of 0.17 is not refused once models=@lf/anthropic has its own entry, in a project that asks no model, or under another models module', async () => {
  const at = await withAnthropicModels(project());
  try {
    writeFileSync(join(at.dir, 'movements/named.mvt'), EXTRACTING);
    appendFileSync(join(at.dir, '.lf/secrets.yaml'), '\nanthropic:\n  external: "@lf/anthropic"\n  api_key: k\n');
    const checked = await at.run('check');
    assert.equal(checked.code, 0, checked.out);
  } finally {
    await at.close();
  }
  const quiet = project();
  appendFileSync(join(quiet, '.lf/secrets.yaml'), '\nanthropic:\n  external: "@lf/anthropic"\n  api_key: k\n');
  const checked = await lf(quiet, ['check']).done;
  assert.equal(checked.code, 0, checked.out);
  const another = project();
  withModelsModule(another);
  writeFileSync(join(another, 'movements/named.mvt'), EXTRACTING);
  appendFileSync(join(another, '.lf/secrets.yaml'), '\nanthropic:\n  external: "@lf/anthropic"\n  api_key: k\n');
  const elsewhere = await lf(another, ['check']).done;
  assert.equal(elsewhere.code, 0, `another models module reads no key of the old entry: ${elsewhere.out}`);
});

test('an environment entry naming the Postgres store by its old name is refused when the store reads its settings', async () => {
  const dir = project();
  appendFileSync(join(dir, 'lf.yaml'), 'core:\n  store: "@builtin/postgres"\n');
  const listed = await lf(dir, ['runs', 'list'], { env: { LF_SECRET__POSTGRES_STORE__EXTERNAL: '@lf/postgres-store', LF_SECRET__POSTGRES_STORE__URL: 'postgres://127.0.0.1:1/lf' } }).done;
  assert.notEqual(listed.code, 0, listed.out);
  assert.ok(listed.out.includes('the secrets entry "postgres_store" names @lf/postgres-store'), listed.out);
  assert.ok(listed.out.includes('(in the environment, LF_SECRET__POSTGRES_STORE__EXTERNAL=store=@builtin/postgres). (BUILTIN_NAME_RETIRED)'), listed.out);
});

test('connect of a built in part by its written form writes the entry of its role and name, and never over another module’s entry', async () => {
  const dir = project();
  mkdirSync(join(dir, 'state'));
  const secrets = join(dir, '.lf/secrets.yaml');
  const connected = await lf(dir, ['connect', 'store=@builtin/sqlite', '--yes', '--setting', 'path=state/run.db']).done;
  assert.equal(connected.code, 0, connected.out);
  assert.match(readFileSync(secrets, 'utf8'), /\nstore_sqlite:\n {2}module: store=@builtin\/sqlite\n {2}path: state\/run\.db\n/);

  const held = project();
  mkdirSync(join(held, 'state'));
  const heldSecrets = join(held, '.lf/secrets.yaml');
  appendFileSync(heldSecrets, '\nstore_sqlite:\n  module: "@acme/x"\n');
  const before = readFileSync(heldSecrets);
  const refused = await lf(held, ['connect', 'store=@builtin/sqlite', '--yes', '--setting', 'path=state/run.db']).done;
  assert.notEqual(refused.code, 0, refused.out);
  assert.ok(refused.out.includes('the secrets entry "store_sqlite" belongs to @acme/x; rename it, then run listen-fire connect store=@builtin/sqlite again'), refused.out);
  assert.deepEqual(readFileSync(heldSecrets), before, 'the secrets file is unchanged');
  assert.ok(!existsSync(join(held, 'state/run.db')), 'nothing was set up');
});

test("a project's own secrets module keeps its bare name and is connected by it", async () => {
  const vault = await serveSecretsModule({ listen: 0, seed: { acme: { external: 'acme_crm', binding: 'legacy', fields: { token: 'dev-acme-token', webhook_secret: 'w' } } } });
  try {
    const dir = project();
    mkdirSync(join(dir, 'externals/acme_vault'));
    writeFileSync(
      join(dir, 'externals/acme_vault/lf-external.yaml'),
      `name: acme_vault\nkind: core\nslot: secrets\nurl: ${vault.url}\nsettings:\n  - { name: vault, label: the vault credentials are kept in }\n`,
    );
    appendFileSync(join(dir, 'lf.yaml'), 'core:\n  secrets: acme_vault\n');
    writeFileSync(join(dir, '.lf/secrets.yaml'), 'acme_vault:\n  module: acme_vault\n  vault: test\n', { mode: 0o600 });
    const checked = await lf(dir, ['check']).done;
    assert.equal(checked.code, 0, checked.out);
    const connected = await lf(dir, ['connect', 'acme_vault', '--yes', '--setting', 'vault=test']).done;
    assert.equal(connected.code, 0, connected.out);
    assert.match(connected.out, /acme_vault answered as a secrets module/);
  } finally {
    await vault.close();
  }
});

test('connect of a built in part by its name alone says how the part is written, and connect of an old name says its new one', async () => {
  const dir = project();
  const bare = await lf(dir, ['connect', '@builtin/postgres']).done;
  assert.notEqual(bare.code, 0, bare.out);
  assert.ok(bare.out.includes('@builtin/postgres is built into listen-fire and fills the store role, so it is written store=@builtin/postgres: listen-fire connect store=@builtin/postgres'), bare.out);

  const old = await lf(dir, ['connect', '@lf/postgres-store']).done;
  assert.notEqual(old.code, 0, old.out);
  assert.ok(
    old.out.includes(
      '@lf/postgres-store was the name of the built in store part before listen-fire 0.18. It is now store=@builtin/postgres: listen-fire connect store=@builtin/postgres (BUILTIN_NAME_RETIRED)',
    ),
    old.out,
  );

  const unknown = await lf(dir, ['connect', 'store=@builtin/nothing']).done;
  assert.notEqual(unknown.code, 0, unknown.out);
  assert.ok(unknown.out.includes('"@builtin/nothing" is not built in (the built in store parts: @builtin/sqlite, @builtin/postgres)'), unknown.out);
  assert.ok(!existsSync(join(dir, '.lf/secrets.yaml')) || !readFileSync(join(dir, '.lf/secrets.yaml'), 'utf8').includes('nothing'), 'nothing was written');
});

test('connect of the SQLite store with a path lists it as set up under its written form', async () => {
  const dir = project();
  mkdirSync(join(dir, 'state'));
  const connected = await lf(dir, ['connect', 'store=@builtin/sqlite', '--yes', '--setting', 'path=state/run.db']).done;
  assert.equal(connected.code, 0, connected.out);
  const listed = await lf(dir, ['modules']).done;
  assert.match(listed.out, /^store=@builtin\/sqlite {2}built-in store module; set up \(listen-fire connect store=@builtin\/sqlite\)$/m);
  assert.match(listed.out, /^store=@builtin\/postgres {2}built-in store module; not set up \(listen-fire connect store=@builtin\/postgres\)$/m);
});

test('credential add of a built in part says it takes no user credential and names the command that sets it up', async () => {
  const dir = project();
  const added = await lf(dir, ['credential', 'add', '--module', 'store=@builtin/postgres', 'k1']).done;
  assert.notEqual(added.code, 0, added.out);
  assert.ok(added.out.includes('store=@builtin/postgres is built into listen-fire and takes no user credential: listen-fire connect store=@builtin/postgres sets it up'), added.out);
});

test('modules show of a built in part is its summary under the written form', async () => {
  const dir = project();
  const shown = await lf(dir, ['modules', 'show', 'store=@builtin/postgres']).done;
  assert.equal(shown.code, 0, shown.out);
  assert.match(shown.out, /^store=@builtin\/postgres \(store slot\)$/m);
  assert.match(shown.out, /setting: url/);
});

const POSTGRES_NEEDS_ROLE = (command: string) =>
  `@builtin/postgres is built into listen-fire and fills the store role, so it is written store=@builtin/postgres: listen-fire ${command} store=@builtin/postgres`;
const POSTGRES_RETIRED = (command: string) =>
  `@lf/postgres-store was the name of the built in store part before listen-fire 0.18. It is now store=@builtin/postgres: listen-fire ${command} store=@builtin/postgres (BUILTIN_NAME_RETIRED)`;

test('credential add of a built in part without its role, or by its old name, is told the same as connect', async () => {
  const dir = project();
  const bare = await lf(dir, ['credential', 'add', '--module', '@builtin/postgres', 'k1']).done;
  assert.notEqual(bare.code, 0, bare.out);
  assert.ok(bare.out.includes(POSTGRES_NEEDS_ROLE('connect')), bare.out);

  const old = await lf(dir, ['credential', 'add', '--module', '@lf/postgres-store', 'k1']).done;
  assert.notEqual(old.code, 0, old.out);
  assert.ok(old.out.includes(POSTGRES_RETIRED('connect')), old.out);
});

test('an installed adapter that is really named like an old built in part is not refused as one', async () => {
  const dir = project();
  mkdirSync(join(dir, 'externals/pg'));
  writeFileSync(join(dir, 'externals/pg/lf-external.yaml'), 'name: "@lf/postgres-store"\nkind: adapter\ncommand: [node, serve.mjs]\n');
  const added = await lf(dir, ['credential', 'add', '--module', '@lf/postgres-store', 'k1']).done;
  assert.ok(!added.out.includes('BUILTIN_NAME_RETIRED'), added.out);
  const shown = await lf(dir, ['modules', 'show', '@lf/postgres-store']).done;
  assert.ok(!shown.out.includes('BUILTIN_NAME_RETIRED'), shown.out);
});

test('modules show of a built in part without its role, or by its old name, says how the part is written now', async () => {
  const dir = project();
  const bare = await lf(dir, ['modules', 'show', '@builtin/postgres']).done;
  assert.notEqual(bare.code, 0, bare.out);
  assert.ok(bare.out.includes(POSTGRES_NEEDS_ROLE('modules show')), bare.out);

  const old = await lf(dir, ['modules', 'show', '@lf/postgres-store']).done;
  assert.notEqual(old.code, 0, old.out);
  assert.ok(old.out.includes(POSTGRES_RETIRED('modules show')), old.out);
});

test('lf.yaml writing a role in a core: value is refused: the key gives the role', async () => {
  const dir = project();
  appendFileSync(join(dir, 'lf.yaml'), 'core:\n  store: "store=@builtin/sqlite"\n');
  const checked = await lf(dir, ['check']).done;
  assert.notEqual(checked.code, 0, checked.out);
  assert.ok(checked.out.includes('core.store: write "@builtin/sqlite": the key gives the role. (MODULE_NAME_INVALID)'), checked.out);
});

test('modules show and modules test of an old built in name that is not installed say its new name, and read no release folder', async () => {
  const dir = project();
  const shown = await lf(dir, ['modules', 'show', '@lf/sqlite-store']).done;
  assert.notEqual(shown.code, 0, shown.out);
  assert.ok(
    shown.out.includes('@lf/sqlite-store was the name of the built in store part before listen-fire 0.18. It is now store=@builtin/sqlite: listen-fire modules show store=@builtin/sqlite (BUILTIN_NAME_RETIRED)'),
    shown.out,
  );
  assert.ok(!shown.out.includes('serve-module'), shown.out);
  const tested = await lf(dir, ['modules', 'test', '@lf/sqlite-store']).done;
  assert.notEqual(tested.code, 0, tested.out);
  assert.ok(tested.out.includes('(BUILTIN_NAME_RETIRED)'), tested.out);
  assert.ok(!tested.out.includes('declares no test kit facts'), tested.out);
});

test('modules test of an old built in name never says the name is retired, since it takes no installed adapter by name', async () => {
  const dir = project();
  mkdirSync(join(dir, 'externals/pg'));
  writeFileSync(join(dir, 'externals/pg/lf-external.yaml'), 'name: "@lf/postgres-store"\nkind: adapter\ncommand: [node, serve.mjs]\n');
  const shown = await lf(dir, ['modules', 'show', '@lf/postgres-store']).done;
  assert.ok(!shown.out.includes('BUILTIN_NAME_RETIRED'), `an installed adapter of that name is shown: ${shown.out}`);
  const tested = await lf(dir, ['modules', 'test', '@lf/postgres-store']).done;
  assert.notEqual(tested.code, 0, tested.out);
  assert.ok(
    tested.out.includes(
      '@lf/postgres-store was the name of the built in store part before listen-fire 0.18, which is now store=@builtin/postgres; a built in part has no test kit facts to run. modules test does not test an adapter installed in a project by its name: to test one, give its folder. (BUILTIN_NAME_RETIRED)',
    ),
    tested.out,
  );
  assert.ok(!tested.out.includes('It is now store=@builtin/postgres: listen-fire modules show'), tested.out);
});

test('modules test of a built in part says it is built in and has no test kit facts, naming it as written', async () => {
  const dir = project();
  for (const written of ['store=@builtin/sqlite', '@builtin/sqlite']) {
    const tested = await lf(dir, ['modules', 'test', written]).done;
    assert.notEqual(tested.code, 0, `${written}: ${tested.out}`);
    assert.ok(
      tested.out.includes(`${written} is built into listen-fire and has no test kit facts to run. modules test takes a module that comes with this listen-fire, or a module's folder.`),
      `${written}: ${tested.out}`,
    );
    assert.ok(!tested.out.includes('starts with @'), `${written}: ${tested.out}`);
  }
});

test('a settings file whose name: or module: has white space at either end is refused, and one under @builtin/ is no way around it', async () => {
  const cases: Array<[string, string, string]> = [
    ['name: " @builtin/sqlite"\nkind: core\nslot: store\ncommand: [node, s.js]\n', 'name', '" @builtin/sqlite" is not a module name.'],
    ['name: bx\nmodule: " @builtin/sqlite"\n', 'module', '" @builtin/sqlite" is not a module name.'],
    ['name: bx\nmodule: "@lf/airtable "\n', 'module', '"@lf/airtable " is not a module name.'],
    ['name: "acme "\ncommand: [node, s.js]\n', 'name', '"acme " has white space at its start or end'],
  ];
  for (const [yaml, field, text] of cases) {
    const dir = project();
    mkdirSync(join(dir, 'externals/x'));
    writeFileSync(join(dir, 'externals/x/lf-external.yaml'), yaml);
    const checked = await lf(dir, ['check']).done;
    assert.notEqual(checked.code, 0, `${yaml}: ${checked.out}`);
    assert.ok(checked.out.includes(`${field}: ${text}`), `${yaml}: ${checked.out}`);
  }
});

test('a settings file whose component: is under @builtin/ is refused as the name: and module: are', async () => {
  const dir = project();
  mkdirSync(join(dir, 'externals/bx'));
  writeFileSync(join(dir, 'externals/bx/lf-external.yaml'), 'name: bx\ncomponent: "@builtin/sqlite"\n');
  const checked = await lf(dir, ['check']).done;
  assert.notEqual(checked.code, 0, checked.out);
  assert.ok(checked.out.includes('component: @builtin/ is kept for the parts built into listen-fire (MODULE_NAME_RESERVED)'), checked.out);
});

test('a settings file whose module: is under @builtin/ is refused, and the package never runs', async () => {
  const dir = project();
  mkdirSync(join(dir, 'externals/bx'));
  writeFileSync(join(dir, 'externals/bx/lf-external.yaml'), 'name: bx\nkind: adapter\nmodule: "@builtin/sqlite"\n');
  const pkg = join(dir, 'node_modules/@builtin/sqlite');
  mkdirSync(pkg, { recursive: true });
  writeFileSync(join(pkg, 'package.json'), JSON.stringify({ name: '@builtin/sqlite', version: '1.0.0', main: 'index.js' }));
  writeFileSync(join(pkg, 'index.js'), 'require("fs").writeFileSync(__dirname + "/RAN", "yes"); module.exports = {};\n');
  const checked = await lf(dir, ['check']).done;
  assert.notEqual(checked.code, 0, checked.out);
  assert.ok(checked.out.includes('module: @builtin/ is kept for the parts built into listen-fire (MODULE_NAME_RESERVED)'), checked.out);
  const shown = await lf(dir, ['modules', 'show', 'bx']).done;
  assert.notEqual(shown.code, 0, shown.out);
  assert.ok(!existsSync(join(pkg, 'RAN')), 'the package did not run');
});

test("a project's own module named near @builtin/ is refused as not a module name", async () => {
  for (const name of ['@builtin/Postgres', '@builtin/postgres ', '@builtin/sqlite/', '@builtin//sqlite']) {
    const dir = project();
    mkdirSync(join(dir, 'externals/x'));
    writeFileSync(join(dir, 'externals/x/lf-external.yaml'), `name: ${JSON.stringify(name)}\nkind: core\nslot: store\ncommand: [node, s.js]\n`);
    appendFileSync(join(dir, 'lf.yaml'), `core:\n  store: ${JSON.stringify(name)}\n`);
    const checked = await lf(dir, ['check']).done;
    assert.notEqual(checked.code, 0, `${name}: ${checked.out}`);
    assert.ok(checked.out.includes(`name: "${name}" is not a module name.`), `${name}: ${checked.out}`);
    assert.ok(checked.out.includes('(MODULE_NAME_INVALID)'), `${name}: ${checked.out}`);
  }
});

test('a module whose entry name is a filled built in part’s is refused when the project loads', async () => {
  const dir = project();
  mkdirSync(join(dir, 'externals/pg'));
  writeFileSync(join(dir, 'externals/pg/lf-external.yaml'), 'name: store_postgres\nurl: http://127.0.0.1:1/\n');
  const before = await lf(dir, ['check']).done;
  assert.ok(!before.out.includes('MODULE_NAME_TAKEN'), before.out);
  appendFileSync(join(dir, 'lf.yaml'), 'core:\n  store: "@builtin/postgres"\n');
  const checked = await lf(dir, ['check']).done;
  assert.notEqual(checked.code, 0, checked.out);
  assert.ok(
    checked.out.includes('externals/pg would be connected as "store_postgres", a name store=@builtin/postgres already has in this project. Remove one of them first. (MODULE_NAME_TAKEN)'),
    checked.out,
  );
});

test('check counts a secrets entry under an old built in name as an error, as run refuses it', async () => {
  const dir = project();
  appendFileSync(join(dir, 'lf.yaml'), 'core:\n  store: "@builtin/postgres"\n');
  const env = { LF_SECRET__POSTGRES_STORE__EXTERNAL: '@lf/postgres-store', LF_SECRET__POSTGRES_STORE__URL: 'postgres://127.0.0.1:1/lf' };
  const checked = await lf(dir, ['check'], { env }).done;
  assert.notEqual(checked.code, 0, checked.out);
  assert.ok(
    checked.out
      .split('\n')
      .includes(
        'the secrets entry "postgres_store" names @lf/postgres-store, the name of the built in store part before listen-fire 0.18. It is now store=@builtin/postgres: change the entry\'s external: to store=@builtin/postgres (in the environment, LF_SECRET__POSTGRES_STORE__EXTERNAL=store=@builtin/postgres). (BUILTIN_NAME_RETIRED)',
      ),
    checked.out,
  );
  assert.match(checked.out, /^1 file\(s\), 1 error\(s\)$/m);
  assert.equal(checked.out.split('names @lf/postgres-store').length - 1, 1, `the refusal is printed once: ${checked.out}`);
  assert.ok(!checked.out.includes('waiting runs were not compared'), checked.out);

  const absent = project();
  appendFileSync(join(absent, 'lf.yaml'), 'core:\n  store: "@builtin/postgres"\n');
  const passes = await lf(absent, ['check']).done;
  assert.equal(passes.code, 0, `a secrets entry that is simply absent is not an error of check: ${passes.out}`);
});

test('connect of a written form it cannot read is refused as not a module name, and asks for no url', async () => {
  const dir = project();
  for (const reference of ['Store=@builtin/postgres', 'store=@builtin/postgres@1', 'store=@builtin/postgres ']) {
    const refused = await lf(dir, ['connect', reference, '--yes']).done;
    assert.notEqual(refused.code, 0, `${reference}: ${refused.out}`);
    assert.ok(refused.out.includes(`"${reference}" is not a module name.`), `${reference}: ${refused.out}`);
    assert.ok(refused.out.includes('A module that fills a role is written role=@scope/name'), `${reference}: ${refused.out}`);
    assert.ok(refused.out.includes('(MODULE_NAME_INVALID)'), `${reference}: ${refused.out}`);
    assert.ok(!refused.out.includes('--url'), `${reference}: ${refused.out}`);
  }
  assert.ok(!existsSync(join(dir, 'externals/postgres')), 'nothing was written');
});

test('a built in name asked for under another role names the role its part fills, and no folder', async () => {
  const dir = project();
  const refused = await lf(dir, ['connect', 'store=@builtin/memory', '--yes']).done;
  assert.notEqual(refused.code, 0, refused.out);
  assert.ok(
    refused.out.includes('"@builtin/memory" is not a built in store part (the built in store parts: @builtin/sqlite, @builtin/postgres); @builtin/memory is the built in limiter part: limiter=@builtin/memory'),
    refused.out,
  );
  assert.ok(!refused.out.includes('externals'), refused.out);
});
