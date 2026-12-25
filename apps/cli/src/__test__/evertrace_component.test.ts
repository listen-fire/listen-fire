// `@lf/evertrace` run as the WebAssembly component it ships (modules/evertrace,
// dist/evertrace.wasm), through the built listen-fire, against the shared fake
// Evertrace (packages/fake-channels): a walk of signals, saved searches and
// lists, each kind of write (a list, a saved search, a signal on a list, a
// signal marked screened), and two polls (a signal arriving, a signal added to
// a list), each read back with `listen-fire runs show`. Evertrace offers no
// plugin functions, so there are none to call.

import './no_module_process';
import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';

import { lf as lfSync } from './example';
import { ok, within } from './step_helpers';
import { lf } from './interactive';

const WASM_PATH = resolve(__dirname, '../../../../modules/evertrace/dist/evertrace.wasm');
const KEY = 'evertrace_component_key';

const PROGRAMS: Record<string, string> = {
  walk: `ev = connect \`@lf/evertrace\` using my_evertrace

function walk(run: <manual-[:Invocations]->>) {
  return {
    signals: ev-[s:Signals]->.Name,
    searches: ev-[s:Searches]->.Title,
    lists: ev-[l:Lists]->.Name,
  }
}

listen to manual-[:Invocations]-> fire walk
`,
  // A saved search's own signals, and the signals on a list: two links followed.
  linked: `ev = connect \`@lf/evertrace\` using my_evertrace

function linked(run: <manual-[:Invocations]->>) {
  search = only(ev-[s:Searches WHERE s.Title == "Stealth founders"]->)
  if (search == null) { fail("no search Stealth founders") }
  list = only(ev-[l:Lists WHERE l.Name == "Pipeline"]->)
  if (list == null) { fail("no list Pipeline") }
  return {
    found: search-[:Signals]->.Name,
    entries: list-[:Entries]->-[:Signal]->.Name,
  }
}

listen to manual-[:Invocations]-> fire linked
`,
  make_list: `ev = connect \`@lf/evertrace\` using my_evertrace

function make_list(run: <manual-[:Invocations]->>) {
  write ev-[:Lists]-> { Name: "Hot founders" }
}

listen to manual-[:Invocations]-> fire make_list
`,
  make_search: `ev = connect \`@lf/evertrace\` using my_evertrace

function make_search(run: <manual-[:Invocations]->>) {
  write ev-[:Searches]-> { Title: "Strong signals" }
}

listen to manual-[:Invocations]-> fire make_search
`,
  add_to_list: `ev = connect \`@lf/evertrace\` using my_evertrace

function add_to_list(run: <manual-[:Invocations]->>) {
  list = only(ev-[l:Lists WHERE l.Name == "Watchlist"]->)
  if (list == null) { fail("no list Watchlist") }
  signal = only(ev-[s:Signals WHERE s.Name == "Ana Costa"]->)
  if (signal == null) { fail("no signal Ana Costa") }
  write (list-[:Entries]->, signal-[:\`List Entries\`]->) { }
}

listen to manual-[:Invocations]-> fire add_to_list
`,
  screen: `ev = connect \`@lf/evertrace\` using my_evertrace

function screen(run: <manual-[:Invocations]->>) {
  signal = only(ev-[s:Signals WHERE s.Name == "Marcus Webb"]->)
  if (signal == null) { fail("no signal Marcus Webb") }
  write signal { Screened: true }
}

listen to manual-[:Invocations]-> fire screen
`,
  signal_arrived: `ev = connect \`@lf/evertrace\` using my_evertrace

function signal_arrived(s: <ev-[:Signals]->>) {
  return s.Name
}

listen to ev-[s:Signals]-> fire signal_arrived
`,
  entry_arrived: `ev = connect \`@lf/evertrace\` using my_evertrace

function entry_arrived(e: <ev-[:\`List Entries\`]->>) {
  return e.\`List Id\`
}

listen to ev-[e:\`List Entries\`]-> fire entry_arrived
`,
};

// Evertrace discovers signals; a program may update one but not create one.
const MAKE_SIGNAL = `ev = connect \`@lf/evertrace\` using my_evertrace

function make_signal(run: <manual-[:Invocations]->>) {
  write ev-[:Signals]-> { Screened: true }
}

listen to manual-[:Invocations]-> fire make_signal
`;

// Far ahead on purpose: a poll's mark is set at arm time from the clock, and a
// row only arrives if it was created after the mark.
const LATER = Date.UTC(2999, 0, 1);

async function fakeChannels(): Promise<{ url: string; seed(...entities: Array<{ entity_type: string; id: string; data: Record<string, unknown> }>): Promise<void>; stop(): Promise<void> }> {
  const cwd = mkdtempSync(join(tmpdir(), 'lf-evertrace-component-fake-'));
  const child: ChildProcess = spawn(process.execPath, [require.resolve('@listen-fire/fake-channels/bin/fake-channels.cjs')], {
    cwd,
    env: { ...process.env, FAKE_CHANNELS_PORT: '0' },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const exited = new Promise<void>((done) => child.once('exit', () => done()));
  const url = await new Promise<string>((found, failed) => {
    createInterface({ input: child.stdout! }).on('line', (line) => {
      const port = /running on http:\/\/127\.0\.0\.1:(\d+)/.exec(line)?.[1];
      if (port !== undefined) found(`http://127.0.0.1:${port}`);
    });
    void exited.then(() => failed(new Error('fake-channels exited before listening')));
  });
  return {
    url,
    seed: async (...entities) => {
      const seeded = await fetch(`${url}/admin/evertrace/seed`, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ entities }),
      });
      assert.equal(seeded.status, 200, await seeded.text());
    },
    stop: async () => (child.kill('SIGTERM'), exited),
  };
}

/** listen-fire run without blocking this process, which serves the fake Evertrace: a step that never ends fails by name. */
async function run(dir: string, ...args: string[]): Promise<{ code: number; out: string }> {
  const running = lf(dir, args);
  try {
    return await within(args.join(' '), running.done);
  } catch (e) {
    running.stop();
    throw e;
  }
}

interface Shown {
  run?: { status?: string; returned?: { value?: unknown }; writeRecords?: Array<{ adapter: string; recordType: string; action?: string; committed?: boolean }> };
}

/** The run a movement's latest run is, as `listen-fire runs show --json` gives it. */
async function shown(dir: string, movement: string): Promise<{ record: Shown; out: string }> {
  const runs = await ok('runs', lf(dir, ['runs']));
  const id = runs.trim().split('\n').find((line) => line.includes(`${movement}:${movement}`))?.split(' ')[0];
  assert.ok(id !== undefined, `no run of ${movement}:\n${runs}`);
  const out = await ok('runs show', lf(dir, ['runs', 'show', id, '--json']));
  return { record: JSON.parse(out) as Shown, out };
}

/** Every run of a movement, newest first, as `listen-fire runs` lists them. */
async function runCount(dir: string, movement: string): Promise<number> {
  const runs = await ok('runs', lf(dir, ['runs']));
  return runs.split('\n').filter((line) => line.includes(`${movement}:${movement}`)).length;
}

test('Evertrace as its WebAssembly component: reads, each write, and two polls', { timeout: 8 * 60_000 }, async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/evertrace build:component`);
  const fake = await fakeChannels();
  try {
    const dir = join(mkdtempSync(join(tmpdir(), 'lf-evertrace-component-')), 'evertrace');
    assert.equal(lfSync(join(dir, '..'), 'init', 'evertrace').code, 0);
    await ok('connect', lf(dir, ['connect', '@lf/evertrace', '--yes']));
    assert.match(readFileSync(join(dir, 'externals/evertrace/lf-external.yaml'), 'utf8'), /^component: "@lf\/evertrace"$/m, 'connect installs Evertrace as its component');
    await ok('credential add', lf(dir, ['credential', 'add', '--module', '@lf/evertrace', 'my_evertrace'], { answers: [KEY, `${fake.url}/evertrace`] }));
    for (const [name, text] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), text);
    const checked = await run(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    // A signal can be updated (`screen`, checked above) but not created: the checker refuses that.
    const makeSignal = join(dir, 'movements', 'make_signal.mvt');
    writeFileSync(makeSignal, MAKE_SIGNAL);
    const refused = await run(dir, 'check');
    rmSync(makeSignal);
    assert.notEqual(refused.code, 0, refused.out);
    assert.match(refused.out, /MOV_WRITE_READ_ONLY_EDGE.*'-\[:Signals\]->' is read-only/, refused.out);

    // The reads: the fake's four signals, two saved searches and two lists.
    const walked = await run(dir, 'run', 'walk');
    assert.equal(walked.code, 0, walked.out);
    const walk = await shown(dir, 'walk');
    assert.equal(walk.record.run?.status, 'completed', walk.out);
    const value = walk.record.run?.returned?.value as { signals: string[]; searches: string[]; lists: string[] };
    assert.deepEqual([...value.signals].sort(), ['Ana Costa', 'Kenji Sato', 'Marcus Webb', 'Priya Narayanan'], walk.out);
    assert.deepEqual([...value.searches].sort(), ['Stealth founders', 'Strong outside Japan'], walk.out);
    assert.deepEqual([...value.lists].sort(), ['Pipeline', 'Watchlist'], walk.out);

    const followed = await run(dir, 'run', 'linked');
    assert.equal(followed.code, 0, followed.out);
    const linked = await shown(dir, 'linked');
    assert.equal(linked.record.run?.status, 'completed', linked.out);
    assert.deepEqual(linked.record.run?.returned?.value, { found: ['Marcus Webb'], entries: ['Priya Narayanan'] }, linked.out);

    // The writes: each reaches the fake and is read back through it. A create
    // is sent as the type's id; the update of a walked signal keeps the stamp
    // the module gave the record, which this module still writes as the name.
    for (const [program, recordType] of [['make_list', 'evertrace:list'], ['make_search', 'evertrace:search'], ['add_to_list', 'evertrace:list_entry'], ['screen', 'Signal']] as const) {
      const wrote = await run(dir, 'run', program);
      assert.equal(wrote.code, 0, `${program}: ${wrote.out}`);
      const written = await shown(dir, program);
      assert.equal(written.record.run?.status, 'completed', written.out);
      assert.ok(
        written.record.run?.writeRecords?.some((w) => w.adapter === 'evertrace' && w.recordType === recordType && w.committed !== false),
        `${program} wrote no ${recordType}:\n${written.out}`,
      );
    }
    const state = (await (await fetch(`${fake.url}/admin/evertrace/state`)).json()) as Record<string, Array<Record<string, unknown>>>;
    assert.ok(state.list?.some((l) => l.name === 'Hot founders'), 'the list was made');
    assert.ok(state.search?.some((s) => s.title === 'Strong signals'), 'the saved search was made');
    assert.ok(state.listEntry?.some((e) => e.listId === 'list_2' && e.signalId === 'sig_3'), 'Ana Costa is on the Watchlist');
    assert.ok(state.screening?.some((s) => s.signalId === 'sig_2'), 'Marcus Webb is screened');

    // The polls: the first of each sets the mark and fires nothing; a signal and
    // a list entry created after it each arrive on the next poll, once.
    for (const program of ['signal_arrived', 'entry_arrived']) {
      const armed = await run(dir, 'run', '--poll', program);
      assert.equal(armed.code, 0, armed.out);
      assert.match(armed.out, new RegExp(`${program}:${program} armed; it fires on changes from now`));
    }
    await fake.seed(
      {
        entity_type: 'signal',
        id: 'sig_new',
        data: { id: 'sig_new', score: 9, source: 'linkedin', firstName: 'Nia', lastName: 'Okafor', city: 'Lagos', country: 'Nigeria', gender: 'woman', linkedinIdStr: 'nia-okafor', signalHash: 'hash_new', discoveredAt: LATER, createdAt: LATER, taggings: [], experiences: [], educations: [] },
      },
      { entity_type: 'listEntry', id: 'entry_new', data: { id: 'entry_new', workspaceId: 'ws_dev_loop', listId: 'list_1', signalId: 'sig_2', addedBy: 'usr_1', createdAt: LATER, updatedAt: LATER } },
    );
    for (const program of ['signal_arrived', 'entry_arrived']) {
      const fired = await run(dir, 'run', '--poll', program);
      assert.equal(fired.code, 0, fired.out);
      assert.equal(await runCount(dir, program), 1, `one arrival, one run of ${program}`);
      const arrival = await shown(dir, program);
      assert.equal(arrival.record.run?.status, 'completed', arrival.out);
    }
    assert.equal((await shown(dir, 'signal_arrived')).record.run?.returned?.value, 'Nia Okafor');
    assert.equal((await shown(dir, 'entry_arrived')).record.run?.returned?.value, 'list_1');
  } finally {
    await fake.stop();
  }
});

// The LIMITS-A review's E1 sequence through the built listen-fire: a list
// with more new entries than one poll reads, and delivered entries removed
// before the next poll. Every entry still arrives, once.
const ENTRY_ID = `ev = connect \`@lf/evertrace\` using my_evertrace

function entry_id(e: <ev-[:\`List Entries\`]->>) {
  return e.Id
}

listen to ev-[e:\`List Entries\`]-> fire entry_id
`;

/** The entries a `run --poll` of entry_id fired runs for, by what each run returned. */
const firedFor = (out: string): string[] => [...out.matchAll(/^ {2}returned "(list_1:entry_new_\d{3})"$/gm)].map((m) => m[1]!);

test('Evertrace as its WebAssembly component: a list that shrank between two polls still delivers every new entry once', { timeout: 8 * 60_000 }, async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @lf/evertrace build:component`);
  const fake = await fakeChannels();
  try {
    const dir = join(mkdtempSync(join(tmpdir(), 'lf-evertrace-shrank-')), 'evertrace');
    assert.equal(lfSync(join(dir, '..'), 'init', 'evertrace').code, 0);
    await ok('connect', lf(dir, ['connect', '@lf/evertrace', '--yes', '--setting', 'list_pages=2']));
    await ok('credential add', lf(dir, ['credential', 'add', '--module', '@lf/evertrace', 'my_evertrace'], { answers: [KEY, `${fake.url}/evertrace`] }));
    writeFileSync(join(dir, 'movements', 'entry_id.mvt'), ENTRY_ID);
    const armed = await run(dir, 'run', '--poll', 'entry_id');
    assert.equal(armed.code, 0, armed.out);

    const ids = Array.from({ length: 250 }, (_, i) => `entry_new_${String(i).padStart(3, '0')}`);
    await fake.seed(
      ...ids.map((id, i) => ({
        entity_type: 'listEntry',
        id,
        data: { id, workspaceId: 'ws_dev_loop', listId: 'list_1', signalId: 'sig_2', addedBy: 'usr_1', createdAt: LATER + i, updatedAt: LATER + i },
      })),
    );
    const first = await run(dir, 'run', '--poll', 'entry_id');
    assert.equal(first.code, 0, first.out);
    const fired = firedFor(first.out);
    assert.ok(fired.length > 160 && fired.length < ids.length, `two pages of 250 new entries: ${fired.length} runs\n${first.out}`);

    // 160 of the delivered entries go (the list is read oldest first, so they are the oldest new ones).
    for (const id of ids.slice(0, 160)) {
      assert.ok(fired.includes(`list_1:${id}`), `${id} was delivered`);
      const removed = await fetch(`${fake.url}/evertrace/lists/list_1/entries/${id}`, { method: 'DELETE', headers: { authorization: `Bearer ${KEY}`, 'x-api-version': '2026-03-11' } });
      assert.equal(removed.status, 200, await removed.text());
    }
    for (let polls = 0; polls < 3; polls++) {
      const next = await run(dir, 'run', '--poll', 'entry_id');
      assert.equal(next.code, 0, next.out);
      fired.push(...firedFor(next.out));
    }
    assert.deepEqual([...fired].sort(), ids.map((id) => `list_1:${id}`), 'each of the 250 new entries fired one run');
  } finally {
    await fake.stop();
  }
});
