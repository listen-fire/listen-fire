// `listen-fire catalog` and `listen-fire check` on the example, clean and refused; and the
// schema projection (checked against the TypeScript reference in
// movement-engine) over introspection shapes the example never sends.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { z } from 'zod';
import { instanceSchemaFromDescriptors } from 'movement-engine/services/translation_graph/movement/schema_projection';
import { schemaEntryPointSchema, schemaTypeDescriptorSchema } from 'engine-contracts/catalog';
import { project } from './example';
import { lfBinary } from './lf_bin';

function edit(dir: string, change: (source: string) => string): void {
  const path = join(dir, 'movements/companies.mvt');
  const source = readFileSync(path, 'utf8');
  const changed = change(source);
  assert.notEqual(changed, source, 'the edit must change the example');
  writeFileSync(path, changed);
}

test('listen-fire catalog: the snapshot of the example\'s external, as one JSON document', () => {
  const dir = project();
  const run = spawnSync(lfBinary(), ['catalog', '--json'], { cwd: dir, encoding: 'utf8' });
  assert.equal(run.status, 0, run.stderr);
  const catalog: unknown = JSON.parse(run.stdout);
  assert.ok(typeof catalog === 'object' && catalog !== null && JSON.stringify(catalog).includes('Company'), run.stdout.slice(0, 300));
});

test('listen-fire catalog: each connection as text, in the notation of modules show, with a line saying how to connect it', () => {
  const dir = project();
  const run = spawnSync(lfBinary(), ['catalog'], { cwd: dir, encoding: 'utf8' });
  assert.equal(run.status, 0, run.stderr);
  assert.match(run.stdout, /^connection acme: #acme_crm$/m);
  assert.match(run.stdout, /^use: c = connect #acme_crm using acme$/m);
  assert.match(run.stdout, /^ {2}Company\b.*\n {4}fields: .*\bName! text\b/m);
  assert.match(run.stdout, /^always connected \(a program names each with no connect; see handbook: system:cron, system:manual, system:system\):$/m);
  // A listen on a schedule reads its tick, so the tick's fields are here.
  assert.match(run.stdout, /^ {2}cron: -\[:Ticks\]-> Tick \[fires\]\n {4}Tick: `Fired at` date, Schedule Cron, Zone Zone$/m);
  assert.match(run.stdout, /^ {2}manual: -\[:Invocations\]-> Invocation \[fires\]\n {4}Invocation: `Fired at` date, .*\bText text\b.*, -\[:Files\]-> File\n {4}File: Name text\b/m);
  assert.match(run.stdout, /^ {2}system: -\[:Events\]-> Event \[fires\]\n {4}Event: `Event Id` text, Kind "Run Failed" \| .*, Attempt number$/m);
  assert.doesNotMatch(run.stdout, /listenSettingsBecome|"adapters"/, 'no JSON, and no retired 0.12 mapping');
});

const CHECKED: Array<{ name: string; change?: (source: string) => string; noSecrets?: true; refused?: RegExp }> = [
  { name: 'the example, clean' },
  { name: 'a name nothing binds and a field the type lacks', change: (s) => s.replace('Name: "Welcome ${company.Name}"', 'Nme: "Welcome ${nobody}"'), refused: /Nme|nobody/ },
  { name: 'a listen on an edge the external does not declare', change: (s) => s.replace('listen to crm-[:Company]->', 'listen to crm-[:Companys]->'), refused: /Companys/ },
  { name: 'a file that does not parse', change: (s) => s.replace('fire welcome', 'fire welcome {'), refused: /./ },
  { name: 'a credential the secrets lack', noSecrets: true, refused: /acme/ },
];

for (const c of CHECKED) {
  test(`listen-fire check: ${c.name}`, () => {
    const dir = project();
    if (c.change !== undefined) edit(dir, c.change);
    if (c.noSecrets === true) rmSync(join(dir, '.lf/secrets.yaml'));
    const run = spawnSync(lfBinary(), ['check'], { cwd: dir, encoding: 'utf8' });
    if (c.refused === undefined) return assert.equal(run.status, 0, run.stdout + run.stderr);
    assert.notEqual(run.status, 0, run.stdout);
    assert.match(run.stdout + run.stderr, c.refused);
  });
}

test('listen-fire check: an update of a type its module changes in place but never creates is held to its fields', () => {
  const dir = project();
  const server = join(dir, 'externals/acme_crm/server.mjs');
  const source = readFileSync(server, 'utf8');
  const theme = `{ typeId: 'Theme', displayName: 'Theme', fields: [{ fieldId: 'Accent', displayName: 'Accent', kind: 'enum', enumValues: ['lime', 'red', 'blue', 'teal', 'amber', 'violet'], writable: true, required: false }], references: [] }`;
  const withTheme = source
    .replace(`    // Reached only along a company's edges;`, `    { typeId: 'Theme', displayName: 'Theme', scope: 'self-configured', writable: false, readable: true },\n    // Reached only along a company's edges;`)
    .replace('describe: ({ typeId }) => ({ ', `describe: ({ typeId }) => ({ Theme: ${theme}, `);
  assert.equal((withTheme.match(/Theme/g) ?? []).length, 5, 'the edit must add the type to the external');
  writeFileSync(server, withTheme);
  // The catalog says it may be changed in place, though never created.
  const catalog = spawnSync(lfBinary(), ['catalog'], { cwd: dir, encoding: 'utf8' });
  assert.equal(catalog.status, 0, catalog.stderr);
  assert.match(catalog.stdout, /^ {2}-\[:Theme\]-> Theme \[r u\]$/m);
  const checked = (body: string) => {
    writeFileSync(join(dir, 'movements/companies.mvt'), `crm = connect #acme_crm using acme\n\nfunction paint() {\n  ${body}\n}\n`);
    return spawnSync(lfBinary(), ['check'], { cwd: dir, encoding: 'utf8' });
  };
  const clean = checked('crm-[t:Theme]-> { write t { Accent: "teal" } }');
  assert.equal(clean.status, 0, clean.stdout + clean.stderr);
  const pink = checked('crm-[t:Theme]-> { write t { Accent: "pink" } }');
  assert.equal(pink.status, 1, pink.stdout + pink.stderr);
  assert.match(pink.stdout + pink.stderr, /MOV_ENUM_UNKNOWN_VALUE[^\n]*pink/);
  const created = checked('write crm-[:Theme]-> { Accent: "teal" }');
  assert.equal(created.status, 1, created.stdout + created.stderr);
  assert.match(created.stdout + created.stderr, /MOV_WRITE_READ_ONLY_EDGE/);
});

test('listen-fire check: a module that declares a retired reference key', () => {
  const dir = project();
  const server = join(dir, 'externals/acme_crm/server.mjs');
  const source = readFileSync(server, 'utf8');
  const stale = source.replace('listenable: true,', 'awaitable: true,');
  assert.notEqual(stale, source, 'the edit must change the external');
  writeFileSync(server, stale);
  const run = spawnSync(lfBinary(), ['check'], { cwd: dir, encoding: 'utf8' });
  assert.equal(run.status, 1, run.stdout + run.stderr);
  assert.match(
    run.stdout + run.stderr,
    /'Comments' declares 'awaitable', retired in 0\.13: declare 'listenable: true' \(and, optionally, 'identity': the landing's field that names an arrival\)/,
  );
});

test('listen-fire check: a module that declares resolvesEmpty', () => {
  const dir = project();
  const server = join(dir, 'externals/acme_crm/server.mjs');
  const source = readFileSync(server, 'utf8');
  const stale = source.replace('listenable: true,', 'listenable: true, resolvesEmpty: true,');
  assert.notEqual(stale, source, 'the edit must change the external');
  writeFileSync(server, stale);
  const run = spawnSync(lfBinary(), ['check'], { cwd: dir, encoding: 'utf8' });
  assert.equal(run.status, 1, run.stdout + run.stderr);
  assert.match(
    run.stdout + run.stderr,
    /'Comments' declares 'resolvesEmpty', retired in 0\.13: a deleted record leaves the wait waiting on every edge, so there is nothing to declare: drop it/,
  );
});

test('listen-fire check: a module whose identity names a field the landing does not declare', () => {
  const dir = project();
  const server = join(dir, 'externals/acme_crm/server.mjs');
  const source = readFileSync(server, 'utf8');
  const stale = source.replace("identity: 'Id',", "identity: 'id',");
  assert.notEqual(stale, source, 'the edit must change the external');
  writeFileSync(server, stale);
  const run = spawnSync(lfBinary(), ['check'], { cwd: dir, encoding: 'utf8' });
  assert.equal(run.status, 1, run.stdout + run.stderr);
  assert.match(run.stdout + run.stderr, /'Comments' names 'id' as its identity, a field its landing 'Comment' does not declare \(it declares: Id, Text\)/);
});

/** The example's external, its source changed by each `[from, to]`. */
function external(dir: string, ...changes: Array<[string, string]>): void {
  const server = join(dir, 'externals/acme_crm/server.mjs');
  const source = readFileSync(server, 'utf8');
  const changed = changes.reduce((text, [from, to]) => text.replace(from, to), source);
  for (const [from] of changes) assert.ok(source.includes(from), `the external has no ${from}`);
  writeFileSync(server, changed);
}

test('listen-fire check and catalog: what a module declares about listening reaches the catalog', () => {
  const dir = project();
  external(
    dir,
    ["identity: 'Id',", "identity: 'Id', delivery: 'connection', carries: ['Company'], attributes: true,"],
    ["identity: 'id',\n      version: 'Version',\n      delivery: 'connection',", "identity: 'Name',\n      version: 'Version',\n      delivery: 'polled', pollEverySeconds: 60,"],
    [
      "{ fieldId: 'Report', displayName: 'Report', kind: 'file', writable: true, required: false },",
      "{ fieldId: 'Report', displayName: 'Report', kind: 'file', writable: true, required: false }, { fieldId: 'Schedule', displayName: 'Schedule', kind: 'owned', owned: { name: 'Cron', format: 'cron' }, writable: false, required: false },",
    ],
    ["    adapterType,\n", "    adapterType, resendWindowSeconds: 259200,\n"],
  );
  const check = spawnSync(lfBinary(), ['check'], { cwd: dir, encoding: 'utf8' });
  assert.equal(check.status, 0, check.stdout + check.stderr);
  const run = spawnSync(lfBinary(), ['catalog', '--json'], { cwd: dir, encoding: 'utf8' });
  assert.equal(run.status, 0, run.stderr);
  const Catalog = z.object({
    adapters: z.record(
      z.string(),
      z.object({ resendWindowSeconds: z.number().optional(), schemas: z.record(z.string(), z.object({ collections: z.record(z.string(), z.unknown()), positions: z.record(z.string(), z.unknown()) })) }),
    ),
  });
  const acme = Catalog.parse(JSON.parse(run.stdout)).adapters.acme_crm;
  assert.ok(acme !== undefined);
  assert.equal(acme.resendWindowSeconds, 259200);
  const schema = Object.values(acme.schemas)[0];
  assert.ok(schema !== undefined);
  assert.deepEqual(schema.collections.Company, { target: 'Company', readable: false, listenable: true, identity: 'Name', version: 'Version', delivery: 'polled', pollEverySeconds: 60 });
  const company = JSON.stringify(schema.positions.Company);
  assert.ok(company.includes('"delivery":"connection","carries":["Company"],"attributes":true'), company);
  assert.ok(company.includes('"Schedule":{"kind":"owned","name":"Cron","owner":"acme_crm","format":"cron"}'), company);
});

const LISTENING_REFUSED: Array<{ name: string; change: [string, string]; refused: RegExp }> = [
  {
    name: 'a polled edge that does not state its interval',
    change: ["identity: 'Id',", "identity: 'Id', delivery: 'polled',"],
    refused: /describes 'Company': 'Comments' declares 'delivery: polled' but no 'pollEverySeconds': state how often the module polls it/,
  },
  {
    name: 'an unbounded edge with nothing to narrow it by',
    change: ["identity: 'Id',", "identity: 'Id', bounded: false,"],
    refused: /'Comments' declares 'bounded: false' but no 'boundedBy': name the fields a listen narrows it by/,
  },
  {
    name: 'a boundedBy that names no field of the landing',
    change: ["identity: 'Id',", "identity: 'Id', bounded: false, boundedBy: ['Author'],"],
    refused: /'Comments' names 'Author' in its boundedBy, a field its landing 'Comment' does not declare \(it declares: Id, Text\)/,
  },
  {
    name: 'carries naming no earlier hop',
    change: ["identity: 'Id',", "identity: 'Id', carries: ['Nope'],"],
    refused: /'Comments' says its arrivals carry earlier hops, but 'carries' names 'Nope', which is no edge into 'Company' or a record before it \(the edges into them: Company\)/,
  },
  {
    name: 'a members change that is neither pushed nor relisted',
    change: ["description: 'A company.", "membersChange: 'polled', description: 'A company."],
    refused: /lists 'Company': 'Company' declares membersChange "polled": expected 'pushed' or \{ relistEverySeconds: <seconds> \}/,
  },
  {
    name: 'a relist interval that is not a whole number of seconds',
    change: ["description: 'A company.", "membersChange: { relistEverySeconds: 1.5 }, description: 'A company."],
    refused: /'Company' declares 'membersChange: \{ relistEverySeconds: 1\.5 \}': expected a positive whole number of seconds/,
  },
  {
    name: 'a root collection that carries earlier hops',
    change: ["description: 'A company.", "carries: ['Company'], description: 'A company."],
    refused: /'Company' says its arrivals carry earlier hops, but 'carries' names 'Company', and 'Company' is a root collection: nothing comes before it/,
  },
  {
    name: 'an owned field that names no scalar',
    change: [
      "{ fieldId: 'Report', displayName: 'Report', kind: 'file', writable: true, required: false },",
      "{ fieldId: 'Report', displayName: 'Report', kind: 'file', writable: true, required: false }, { fieldId: 'Schedule', displayName: 'Schedule', kind: 'owned', writable: false, required: false },",
    ],
    refused: /describes 'Company': 'Schedule' is of kind 'owned' but declares no 'owned\.name': name the scalar its adapter parses/,
  },
  {
    name: 'a resend window that is not a number of seconds',
    change: ["    adapterType,\n", "    adapterType, resendWindowSeconds: 0,\n"],
    refused: /resendWindowSeconds: expected a positive whole number/,
  },
  {
    name: 'a refusal with a field named Message',
    change: ["  deletable: true,\n", "  deletable: true,\n  refusals: [{ kind: 'LegalHold', fields: { Message: { kind: 'string' } } }],\n"],
    refused: /describes 'Company': 'Company' refusal 'LegalHold' has a field named 'Message'/,
  },
  {
    name: 'a refusal kind declared twice',
    change: ["  deletable: true,\n", "  deletable: true,\n  refusals: [{ kind: 'Locked' }, { kind: 'Locked' }],\n"],
    refused: /describes 'Company': 'Company' refusal 'Locked' is declared twice/,
  },
];

for (const c of LISTENING_REFUSED) {
  test(`listen-fire check: a module that declares ${c.name}`, () => {
    const dir = project();
    external(dir, c.change);
    const run = spawnSync(lfBinary(), ['check'], { cwd: dir, encoding: 'utf8' });
    assert.equal(run.status, 1, run.stdout + run.stderr);
    assert.match(run.stdout + run.stderr, c.refused);
  });
}

// ── The schema projection over shapes the example's external never sends ──

const Introspection = z.object({
  adapterType: z.string(),
  entries: z.array(schemaEntryPointSchema),
  reached: z.array(schemaEntryPointSchema).optional(),
  allEntries: z.array(schemaEntryPointSchema).optional(),
  descriptors: z.array(z.tuple([z.string(), schemaTypeDescriptorSchema])),
  metaDescriptor: schemaTypeDescriptorSchema.optional(),
  supportsInPlaceUpdate: z.boolean(),
  edgesCarryProperties: z.boolean().optional(),
  lazilyWalked: z.boolean().optional(),
});

const field = (fieldId: string, kind: string, extra: Record<string, unknown> = {}) => ({ fieldId, displayName: fieldId, kind, writable: false, required: false, ...extra });
const entry = (typeId: string, displayName: string, extra: Record<string, unknown> = {}) => ({ typeId, displayName, readable: true, writable: true, scope: 'self-configured', ...extra });

const INTROSPECTIONS: Record<string, unknown> = {
  'a wide adapter: kinds, clashes, unions, write unions, discriminated writes': {
    adapterType: 'wide',
    supportsInPlaceUpdate: true,
    entries: [
      entry('co', 'Company'),
      entry('pp', 'Person', { collectionName: 'People' }),
      entry('nt', 'Note', { readable: false, writable: false }),
      entry('dl', 'Deal'),
      entry('dla', 'Deal A', { readable: false, writable: false }),
      entry('co2', 'Company', { writable: false }),
      entry('ud', 'Ghost', { writable: false }),
      entry('w', 'Weird', { collectionName: '@weird' }),
      entry('th', 'Theme', { writable: false, listenable: true }),
    ],
    descriptors: [
      [
        'co',
        {
          typeId: 'co',
          displayName: 'Company',
          deletable: true,
          fields: [
            field('name', 'string', { displayName: 'Name', writable: true, required: true, description: 'The legal name' }),
            field('tags', 'string', { displayName: 'Tags', cardinality: 'many', knownValues: ['vip', 'lead'], knownValuePattern: '^t_' }),
            field('stage', 'enum', { displayName: 'Stage', enumValues: ['new', 'won'], writable: true }),
            field('loose', 'enum', { displayName: 'Loose' }),
            field('meta', 'json', { displayName: 'Meta' }),
            field('score', 'number', { displayName: 'Score', capability: { filterOperators: ['eq', 'gt'], orderable: true } }),
            field('secret', 'string', { displayName: 'Secret', writable: true, readable: false }),
            field('name2', 'string', { displayName: 'Name' }),
            field('where', 'date', { displayName: '2' }),
            field('people_ref', 'reference', { displayName: 'People Ref' }),
          ],
          references: [
            { fieldId: 'people', name: 'People', targetTypeId: 'pp', cardinality: 'many', direction: 'outgoing', writable: true, required: true, listenable: true, cursor: false, identity: 'Email', version: 'Email' },
            { fieldId: 'notes', name: 'Notes', targetTypeId: 'nt', cardinality: 'many', direction: 'outgoing', readable: false, linkable: false, sequenced: 'chronological' },
            { fieldId: 'related', name: 'Related', targetTypeId: 'pp', targetTypeIds: ['pp', 'dl', 'pp'], cardinality: 'many', direction: 'outgoing', writable: true },
            { fieldId: 'orphan', name: 'Orphan', targetTypeId: 'missing', cardinality: 'one', direction: 'outgoing' },
            { fieldId: '_resources', name: 'Resources', targetTypeId: 'res', cardinality: 'many', direction: 'outgoing' },
            { fieldId: 'old', name: '@old', targetTypeId: 'pp', cardinality: 'one', direction: 'outgoing' },
            { fieldId: 'lead', name: 'Lead', targetTypeId: 'pp', cardinality: 'one', neverEmpty: true, direction: 'outgoing' },
          ],
          uniquenessConstraints: { any: [{ all: [{ field: 'name' }] }, { all: [{ field: 'people' }] }, { all: [{ field: 'nope' }] }, { all: [] }] },
          supportsFuzzyResolution: ['name', 'secret', 'missing'],
          writeUnion: { variants: [{ name: 'byName', fields: ['name', 'secret'] }, { name: 'byStage', fields: ['stage', 'name'] }] },
        },
      ],
      ['pp', { typeId: 'pp', displayName: 'Person', fields: [field('email', 'string', { displayName: 'Email', writable: true, pinned: true })], references: [] }],
      ['nt', { typeId: 'nt', displayName: 'Note', fields: [field('text', 'string', { displayName: 'Text' })], references: [] }],
      [
        'dl',
        {
          typeId: 'dl',
          displayName: 'Deal',
          uniquenessAuthorable: false,
          fields: [
            field('kind', 'enum', { displayName: 'Kind', enumValues: ['A', 'B'], writable: true, required: true }),
            field('amount', 'number', { displayName: 'Amount', writable: true, description: '' }),
          ],
          references: [{ fieldId: 'variant', name: 'Variant', targetTypeId: 'dla', cardinality: 'one', direction: 'outgoing', writable: true }],
          discriminatedWrite: { discriminant: 'Kind', variantTypes: { A: 'Deal A', B: 'Never Described' } },
        },
      ],
      ['dla', { typeId: 'dla', displayName: 'Deal A', fields: [field('extra', 'string', { displayName: 'Extra', writable: true, required: true })], references: [] }],
      ['co2', { typeId: 'co2', displayName: 'Company', fields: [], references: [] }],
      ['w', { typeId: 'w', displayName: 'Weird', fields: [field('x', 'boolean', { displayName: 'X', writable: true })], references: [] }],
      ['th', { typeId: 'th', displayName: 'Theme', fields: [field('accent', 'enum', { displayName: 'Accent', enumValues: ['lime', 'red'], writable: true })], references: [] }],
    ],
  },
  'a walked instance: a root descriptor, reached types, a scoped describe': {
    adapterType: 'walked',
    supportsInPlaceUpdate: false,
    edgesCarryProperties: true,
    lazilyWalked: true,
    entries: [entry('base', 'Base', { writable: false })],
    allEntries: [entry('base', 'Base', { writable: false }), entry('other', 'Other', { writable: false })],
    reached: [entry('tbl', 'Table', { readable: false })],
    metaDescriptor: {
      typeId: '__meta',
      displayName: 'Root',
      fields: [],
      references: [
        { fieldId: 'base', name: 'Base', targetTypeId: 'base', cardinality: 'many', direction: 'outgoing', capability: { filter: 'native', supportsLimit: true } },
        { fieldId: 'gone', name: 'Gone', targetTypeId: 'base', cardinality: 'many', direction: 'outgoing', capability: { order: 'bounded', supportsLimit: false, naturalOrder: { field: 'Cell', direction: 'desc' } } },
      ],
    },
    descriptors: [
      ['base', { typeId: 'base', displayName: 'Base', fields: [], references: [{ fieldId: 'tables', name: 'Tables', targetTypeId: 'tbl', cardinality: 'many', direction: 'outgoing' }, { fieldId: 'later', name: 'Later', targetTypeId: 'unwalked', cardinality: 'many', direction: 'outgoing' }] }],
      ['tbl', { typeId: 'tbl', displayName: 'Table', fields: [field('cell', 'string', { displayName: 'Cell', writable: true })], references: [] }],
    ],
  },
  'a listening adapter: a listenable root, what edges say of their arrivals, owned scalars': {
    adapterType: 'listening',
    supportsInPlaceUpdate: false,
    entries: [
      entry('tick', 'Tick', {
        collectionName: 'Ticks',
        readable: false,
        writable: false,
        listenable: true,
        identity: 'Fired At',
        bounded: false,
        boundedBy: ['Schedule'],
        delivery: 'polled',
        pollEverySeconds: 60,
        addressed: true,
        // No root descriptor here: the entry says what its collection takes.
        capability: { filter: 'native', supportsLimit: false },
      }),
      entry('base', 'Base', { collectionName: 'Bases', writable: false, membersChange: 'pushed' }),
      entry('tbl', 'Table', { readable: false, writable: false }),
      entry('chg', 'Change', { readable: false, writable: false }),
      entry('log', 'Log', { readable: false }),
    ],
    descriptors: [
      [
        'tick',
        {
          typeId: 'tick',
          displayName: 'Tick',
          fields: [
            field('fired', 'date', { displayName: 'Fired At' }),
            field('schedule', 'owned', { displayName: 'Schedule', owned: { name: 'Cron', format: 'cron' } }),
            field('keys', 'owned', { displayName: 'Keys', cardinality: 'many', owned: { name: 'Key', allowPattern: '^[a-z]+$' } }),
          ],
          references: [],
        },
      ],
      ['base', { typeId: 'base', displayName: 'Base', fields: [], references: [{ fieldId: 'tables', name: 'Tables', targetTypeId: 'tbl', cardinality: 'many', direction: 'outgoing', membersChange: { relistEverySeconds: 300 } }] }],
      [
        'tbl',
        {
          typeId: 'tbl',
          displayName: 'Table',
          fields: [],
          references: [
            { fieldId: 'changes', name: 'Changes', targetTypeId: 'chg', cardinality: 'many', direction: 'outgoing', readable: false, listenable: true, identity: 'Id', cursor: true, delivery: 'scope', carries: ['Bases', 'Tables'], attributes: true },
          ],
        },
      ],
      ['chg', { typeId: 'chg', displayName: 'Change', fields: [field('id', 'string', { displayName: 'Id' })], references: [] }],
      ['log', { typeId: 'log', displayName: 'Log', fields: [field('line', 'string', { displayName: 'Line', writable: true })], references: [] }],
    ],
  },
  // A record field's type is described though marked not readable, as is a
  // type that type holds, so a written value is held to it.
  'record fields that hold types marked not readable, and a union with a member marked not readable': {
    adapterType: 'holding',
    supportsInPlaceUpdate: false,
    entries: [
      entry('deal', 'Deal'),
      entry('money', 'money', { readable: false, writable: false }),
      entry('fx', 'fx', { readable: false, writable: false }),
      entry('note', 'Note', { readable: false, writable: false }),
      entry('task', 'Task', { writable: false }),
    ],
    descriptors: [
      [
        'deal',
        {
          typeId: 'deal',
          displayName: 'Deal',
          fields: [field('name', 'string', { displayName: 'Name', writable: true }), field('value', 'record', { displayName: 'Value', writable: true, record: { typeId: 'money' } })],
          references: [{ fieldId: 'about', name: 'About', targetTypeId: 'note', targetTypeIds: ['note', 'task'], cardinality: 'many', direction: 'outgoing' }],
        },
      ],
      ['money', { typeId: 'money', displayName: 'money', fields: [field('amount', 'number'), field('rate', 'record', { record: { typeId: 'fx' } })], references: [] }],
      ['fx', { typeId: 'fx', displayName: 'fx', fields: [field('to', 'string')], references: [] }],
      ['note', { typeId: 'note', displayName: 'Note', fields: [field('text', 'string', { displayName: 'Text' })], references: [] }],
      ['task', { typeId: 'task', displayName: 'Task', fields: [field('title', 'string', { displayName: 'Title' })], references: [] }],
    ],
  },
  'a type that declares refusals, written only and written and read': {
    adapterType: 'refusing',
    supportsInPlaceUpdate: true,
    entries: [entry('co', 'Company'), entry('hl', 'Hold', { readable: false })],
    descriptors: [
      [
        'co',
        {
          typeId: 'co',
          displayName: 'Company',
          fields: [field('name', 'string', { displayName: 'Name', writable: true })],
          references: [],
          refusals: [
            {
              kind: 'LegalHold',
              description: 'A legal hold forbids the change.',
              fields: { 'Rule text': { kind: 'string' }, Until: { kind: 'date' }, Stamped: { kind: 'datetime' }, Ids: { kind: 'number', cardinality: 'many' }, Flagged: { kind: 'boolean' } },
            },
            { kind: 'Locked', description: '' },
          ],
        },
      ],
      ['hl', { typeId: 'hl', displayName: 'Hold', fields: [field('reason', 'string', { displayName: 'Reason', writable: true })], references: [], refusals: [{ kind: 'Expired', fields: { On: { kind: 'date' } } }] }],
    ],
  },
  // A type only written to has no position to carry the name it shows, so a
  // module whose ids are its names must get a write shape with no name on it.
  'a type only written to, whose id is its name': {
    adapterType: 'writing',
    supportsInPlaceUpdate: false,
    entries: [entry('Notes', 'Notes', { readable: false })],
    descriptors: [['Notes', { typeId: 'Notes', displayName: 'Notes', fields: [field('title', 'string', { displayName: 'Title', writable: true })], references: [] }]],
  },
  // Two bases' tables of one name are two types, each under the module's id.
  'two types of one connection that share a name': {
    adapterType: 'bases',
    supportsInPlaceUpdate: false,
    entries: [entry('tblA', 'Deals', { collectionName: 'Pipeline Deals' }), entry('tblB', 'Deals', { collectionName: 'Ops Deals' })],
    descriptors: [
      ['tblA', { typeId: 'tblA', displayName: 'Deals', fields: [field('stage', 'string', { displayName: 'Stage', writable: true })], references: [] }],
      ['tblB', { typeId: 'tblB', displayName: 'Deals', fields: [field('amount', 'number', { displayName: 'Amount', writable: true })], references: [] }],
    ],
  },
  'a type only written to, whose id is not its name': {
    adapterType: 'writing',
    supportsInPlaceUpdate: false,
    entries: [entry('tblNote', 'Notes', { readable: false })],
    descriptors: [['tblNote', { typeId: 'tblNote', displayName: 'Notes', fields: [field('title', 'string', { displayName: 'Title', writable: true })], references: [] }]],
  },
  // The ids sort the other way from the names (`Note` before `Task`, `tbl2`
  // after `tbl1`), so a union key made from names, or a display made from
  // ids, differs between the two projections.
  'a union whose members\' ids are not their names': {
    adapterType: 'linking',
    supportsInPlaceUpdate: false,
    entries: [entry('tblDeal', 'Deal'), entry('tbl2', 'Note', { readable: false, writable: false }), entry('tbl1', 'Task', { writable: false })],
    descriptors: [
      [
        'tblDeal',
        {
          typeId: 'tblDeal',
          displayName: 'Deal',
          fields: [field('name', 'string', { displayName: 'Name', writable: true })],
          references: [{ fieldId: 'about', name: 'About', targetTypeId: 'tbl2', targetTypeIds: ['tbl2', 'tbl1'], cardinality: 'many', direction: 'outgoing', writable: true }],
        },
      ],
      ['tbl2', { typeId: 'tbl2', displayName: 'Note', fields: [field('text', 'string', { displayName: 'Text', writable: true })], references: [] }],
      ['tbl1', { typeId: 'tbl1', displayName: 'Task', fields: [field('title', 'string', { displayName: 'Title', writable: true })], references: [] }],
    ],
  },
  // A type no describe answered shows its name beside its held-only mark: the
  // one position that writes both, in the order the two projections must agree on.
  'a record field that holds a type nothing described, whose id is not its name': {
    adapterType: 'holding',
    supportsInPlaceUpdate: false,
    entries: [entry('tblDeal', 'Deal'), entry('tblMoney', 'money', { readable: false, writable: false })],
    descriptors: [['tblDeal', { typeId: 'tblDeal', displayName: 'Deal', fields: [field('value', 'record', { displayName: 'Value', writable: true, record: { typeId: 'tblMoney' } })], references: [] }]],
  },
  'a record field that holds a type whose id is not its name': {
    adapterType: 'holding',
    supportsInPlaceUpdate: false,
    entries: [entry('tblDeal', 'Deal'), entry('tblMoney', 'money', { readable: false, writable: false })],
    descriptors: [
      ['tblDeal', { typeId: 'tblDeal', displayName: 'Deal', fields: [field('value', 'record', { displayName: 'Value', writable: true, record: { typeId: 'tblMoney' } })], references: [] }],
      ['tblMoney', { typeId: 'tblMoney', displayName: 'money', fields: [field('amount', 'number')], references: [] }],
    ],
  },
  // Each variant names its type by the name it shows (`Deal A`), one by its
  // id (`dlb`), and one by a name two types show (`Note`), which builds nothing.
  'a write whose variants name types whose ids are not their names': {
    adapterType: 'variants',
    supportsInPlaceUpdate: false,
    entries: [
      entry('dl', 'Deal'),
      entry('dla', 'Deal A', { readable: false, writable: false }),
      entry('dlb', 'Deal B', { readable: false, writable: false }),
      entry('nt1', 'Note', { readable: false, writable: false }),
      entry('nt2', 'Note', { readable: false, writable: false }),
    ],
    descriptors: [
      [
        'dl',
        {
          typeId: 'dl',
          displayName: 'Deal',
          fields: [field('kind', 'enum', { displayName: 'Kind', enumValues: ['A', 'B', 'N'], writable: true, required: true })],
          references: [],
          discriminatedWrite: { discriminant: 'Kind', variantTypes: { A: 'Deal A', B: 'dlb', N: 'Note' } },
        },
      ],
      ['dla', { typeId: 'dla', displayName: 'Deal A', fields: [field('extra', 'string', { displayName: 'Extra', writable: true, required: true })], references: [] }],
      ['dlb', { typeId: 'dlb', displayName: 'Deal B', fields: [field('other', 'string', { displayName: 'Other', writable: true, required: true })], references: [] }],
      ['nt1', { typeId: 'nt1', displayName: 'Note', fields: [field('text', 'string', { displayName: 'Text', writable: true })], references: [] }],
      ['nt2', { typeId: 'nt2', displayName: 'Note', fields: [field('body', 'string', { displayName: 'Body', writable: true })], references: [] }],
    ],
  },
};

/** What each introspection must make the projection say, so a parity over
 *  an output that exercises nothing cannot pass for one. */
const EXERCISES: Record<string, { members: string[]; notes: number }> = {
  'a wide adapter: kinds, clashes, unions, write unions, discriminated writes': {
    members: ['listenable', 'cursor', 'identity', 'version', 'unions', 'unionDisplayNames', 'createShapes', 'updateShapes', 'discriminated', 'writeOnlyProperties', 'ambiguousProperties', 'pinnedProperties', 'propertyCapabilities', 'nativeUniqueness', 'fuzzyResolution', 'writeUnion', 'requiredEdges', 'fieldDocs', 'resources', 'polymorphic', 'holds'],
    notes: 6,
  },
  'a walked instance: a root descriptor, reached types, a scoped describe': { members: ['capability', 'edgesCarryProperties', 'undescribed'], notes: 1 },
  'a type that declares refusals, written only and written and read': { members: ['refusals'], notes: 0 },
  'a type only written to, whose id is its name': { members: ['writableRoots'], notes: 0 },
  'two types of one connection that share a name': { members: ['tblA', 'tblB', 'Pipeline Deals', 'Ops Deals', 'displayName'], notes: 0 },
  'a type only written to, whose id is not its name': { members: ['tblNote', 'displayName'], notes: 0 },
  'a union whose members\' ids are not their names': { members: ['unions', 'unionDisplayNames', 'createShapes', 'tbl1', 'tbl2', 'displayName'], notes: 0 },
  'a record field that holds a type nothing described, whose id is not its name': { members: ['tblMoney', 'undescribed', 'heldOnly', 'displayName'], notes: 0 },
  'a record field that holds a type whose id is not its name': { members: ['tblMoney', 'heldOnly', 'displayName'], notes: 0 },
  'record fields that hold types marked not readable, and a union with a member marked not readable': { members: ['money', 'fx', 'unions', 'heldOnly'], notes: 0 },
  'a write whose variants name types whose ids are not their names': { members: ['discriminated', 'A', 'B', 'Extra', 'Other'], notes: 1 },
  'a listening adapter: a listenable root, what edges say of their arrivals, owned scalars': {
    members: ['readable', 'listenable', 'capability', 'identity', 'cursor', 'bounded', 'boundedBy', 'delivery', 'pollEverySeconds', 'carries', 'attributes', 'addressed', 'membersChange', 'owner', 'allowPattern', 'format'],
    notes: 0,
  },
};

for (const [name, raw] of Object.entries(INTROSPECTIONS)) {
  test(`listen-fire projects a schema as the reference projection does: ${name}`, () => {
    const input = Introspection.parse(raw);
    const expected = instanceSchemaFromDescriptors({ ...input, descriptors: new Map(input.descriptors) });
    const exercised = EXERCISES[name];
    assert.ok(exercised !== undefined);
    const text = JSON.stringify(expected.schema);
    for (const member of exercised.members) assert.ok(text.includes(`"${member}":`), `the projection says nothing of ${member}`);
    assert.ok(expected.notes.length >= exercised.notes, expected.notes.join('\n'));
    const rust = spawnSync(lfBinary(), ['--project-schema'], { input: JSON.stringify(input), encoding: 'utf8' });
    assert.equal(rust.status, 0, rust.stderr);
    assert.equal(rust.stdout.trim(), JSON.stringify({ schema: expected.schema, notes: expected.notes }));
  });
}
