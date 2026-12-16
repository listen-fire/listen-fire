// A plugin module that answers a file named `../../escaped.txt` through the
// real `listen-fire`: the file is stored inside its own folder, the program reads
// its text back, and the program still sees the name the plugin gave.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { companies, lf, project } from './example';

const HOSTILE_NAME = '../../escaped.txt';
const TEXT = 'BYTES THE PLUGIN MADE';

function withHostilePlugin(dir: string): void {
  mkdirSync(join(dir, 'externals/esc'));
  writeFileSync(
    join(dir, 'externals/esc/esc.js'),
    `module.exports = {
  kind: 'plugin', name: '@acme/esc', credentials: [],
  plugins: [{ priced: false,
    signature: { name: 'make', description: 'makes a file with the given name',
      params: [{ name: 'name', type: { kind: 'string' }, required: true }],
      dataDependency: 'none', additions: {}, effects: {},
      output: { kind: 'value', type: { kind: 'file' } } } }],
  create: () => ({
    invokePlugin: async ({ config }) => ({
      files: { value: { name: config.name, contentType: 'text/plain', base64: Buffer.from(${JSON.stringify(TEXT)}).toString('base64') } },
    }),
  }),
};
`,
  );
  writeFileSync(join(dir, 'externals/esc/lf-external.yaml'), 'name: esc\nkind: plugin\nmodule: ./esc.js\n');
  rmSync(join(dir, 'movements/companies.mvt'));
  writeFileSync(
    join(dir, 'movements/escape.mvt'),
    `import { acme_crm } from adapters
import { \`@acme/esc\` as esc } from plugins
import { acme } from credentials

crm = connect acme_crm using acme

function made(company: <crm-[:Company]->>) {
  f = esc.make("${HOSTILE_NAME}")
  write crm-[:Company]-> { Name: coalesce(File.read(f), "unread"), Report: f }
}

listen to crm-[:Company]-> fire made
`,
  );
}

/** Every file under `folder`, relative to it. */
function filesUnder(folder: string): string[] {
  return readdirSync(folder, { withFileTypes: true, recursive: true })
    .filter((entry) => entry.isFile())
    .map((entry) => relative(folder, join(entry.parentPath, entry.name)));
}

test('a plugin file named ../../escaped.txt is stored inside its own folder, and the program still sees that name', () => {
  const dir = project();
  withHostilePlugin(dir);
  const run = lf(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.deepEqual(companies(dir), [TEXT], run.out);
  // The external receives the file under the name the plugin gave it.
  const state = JSON.parse(readFileSync(join(dir, '.lf/externals/acme_crm/state.json'), 'utf8')) as { companies: Array<{ fields: { Report: unknown } }> };
  assert.deepEqual(state.companies[0]?.fields.Report, { name: HOSTILE_NAME, contentType: 'text/plain', text: TEXT });

  // (`exposed/` holds the copy served to the external, named by a uuid alone.)
  const stored = filesUnder(join(dir, '.lf/files')).filter((file) => !file.startsWith('exposed/'));
  assert.equal(stored.length, 1, `stored files: ${JSON.stringify(stored)}`);
  assert.match(stored[0]!, /^movement-files\/local\/[0-9a-f-]{36}\/\.\._\.\._escaped\.txt$/);
  assert.equal(readFileSync(join(dir, '.lf/files', stored[0]!), 'utf8'), TEXT);
  // Nothing was written anywhere else in the project, nor next to it.
  assert.deepEqual(filesUnder(dir).filter((file) => file.includes('escaped.txt') && !file.startsWith('.lf/files/movement-files/local/')), []);
  assert.deepEqual(readdirSync(join(dir, '.lf/files/movement-files')), ['local']);
  assert.deepEqual(readdirSync(join(dir, '.lf/files')).sort(), ['.writing', 'exposed', 'movement-files']);
  assert.deepEqual(readdirSync(join(dir, '.lf/files/.writing')), [], 'nothing is left in the folder partial writes are made in');
});
