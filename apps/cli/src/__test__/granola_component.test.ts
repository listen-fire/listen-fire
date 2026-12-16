// `@lf/granola` run as the WebAssembly component it ships (modules/granola,
// dist/granola.wasm), through the built listen-fire, against the shared fake
// Granola (packages/fake-channels): a walk of the meetings, and a poll that
// brings an arrival, each read back with `listen-fire runs show`. Granola
// writes nothing and offers no plugin functions, so there is neither to prove.

import './no_module_process';
import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';

import { lf as lfSync } from './example';
import { ok, within } from './step_helpers';
import { lf } from './interactive';

const WASM_PATH = resolve(__dirname, '../../../../modules/granola/dist/granola.wasm');
const KEY = 'granola_component_key';

const PROGRAMS: Record<string, string> = {
  walk: `notes = connect \`@lf/granola\` using my_granola

function walk(run: <manual-[:Invocations]->>) {
  return notes-[n:Meetings]->.Title
}

listen to manual-[:Invocations]-> fire walk
`,
  arrivals: `notes = connect \`@lf/granola\` using my_granola

function arrivals(n: <notes-[:Meetings]->>) {
  return "\${n.Title}: \${n.Summary}"
}

listen to notes-[n:Meetings WHERE List.includes(n.Folders, "deals")]-> fire arrivals
`,
};

function note(id: string, options: { title: string; at: string; folders?: string[]; summary?: string }) {
  return {
    entity_type: 'note',
    id,
    data: {
      id,
      object: 'note',
      title: options.title,
      owner: { name: 'Priya Owner', email: 'priya@fund.example' },
      created_at: options.at,
      updated_at: options.at,
      calendar_event: null,
      attendees: [],
      folder_membership: (options.folders ?? []).map((name) => ({ id: `fld_${name}`, name })),
      summary_text: options.summary ?? '',
      summary_markdown: null,
      transcript: null,
    },
  };
}

async function fakeChannels(): Promise<{ url: string; seed(...entities: ReturnType<typeof note>[]): Promise<void>; stop(): Promise<void> }> {
  const cwd = mkdtempSync(join(tmpdir(), 'lf-granola-component-fake-'));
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
      const seeded = await fetch(`${url}/admin/granola/seed`, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ entities }),
      });
      assert.equal(seeded.status, 200, await seeded.text());
    },
    stop: async () => (child.kill('SIGTERM'), exited),
  };
}

/** listen-fire run without blocking this process, which serves the fake Granola: a step that never ends fails by name. */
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
  run?: { status?: string; returned?: { value?: unknown } };
}

/** The run a movement's latest run is, as `listen-fire runs show --json` gives it. */
async function shown(dir: string, movement: string): Promise<{ record: Shown; out: string }> {
  const runs = await ok('runs', lf(dir, ['runs']));
  const id = runs.trim().split('\n').find((line) => line.includes(`${movement}:${movement}`))?.split(' ')[0];
  assert.ok(id !== undefined, `no run of ${movement}:\n${runs}`);
  const out = await ok('runs show', lf(dir, ['runs', 'show', id, '--json']));
  return { record: JSON.parse(out) as Shown, out };
}

test('Granola as its WebAssembly component: a walk of the meetings and a polled meeting arriving', { timeout: 5 * 60_000 }, async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/granola build:component`);
  const fake = await fakeChannels();
  try {
    await fake.seed(
      note('note-a', { title: 'Series A sync', at: '2026-10-01T10:00:00Z', summary: 'We agreed the terms.' }),
      note('note-b', { title: 'Hiring review', at: '2026-10-02T10:00:00Z', summary: 'Two offers out.' }),
      // Neither a summary nor a transcript: not a meeting yet, so no walk lists it.
      note('note-empty', { title: 'Blank', at: '2026-10-03T10:00:00Z' }),
    );

    const dir = join(mkdtempSync(join(tmpdir(), 'lf-granola-component-')), 'granola');
    assert.equal(lfSync(join(dir, '..'), 'init', 'granola').code, 0);
    await ok('connect', lf(dir, ['connect', '@lf/granola', '--yes']));
    assert.match(readFileSync(join(dir, 'externals/granola/lf-external.yaml'), 'utf8'), /^component: "@lf\/granola"$/m, 'connect installs Granola as its component');
    await ok('credential add', lf(dir, ['credential', 'add', '--module', '@lf/granola', 'my_granola'], { answers: [KEY, `${fake.url}/granola`] }));
    for (const [name, text] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), text);
    const checked = await run(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    // The walk: every meeting with something in it, newest first.
    const walked = await run(dir, 'run', 'walk');
    assert.equal(walked.code, 0, walked.out);
    const walk = await shown(dir, 'walk');
    assert.equal(walk.record.run?.status, 'completed', walk.out);
    assert.deepEqual(walk.record.run?.returned?.value, ['Hiring review', 'Series A sync'], walk.out);

    // The poll: the first sets the mark and fires nothing; a meeting in the
    // folder that changes after it arrives on the next, and fires once, and
    // one outside the folder is not heard.
    const armed = await run(dir, 'run', '--poll', 'arrivals');
    assert.equal(armed.code, 0, armed.out);
    assert.match(armed.out, /granola: arrivals:arrivals armed; it fires on changes from now/);
    // Far ahead on purpose: the mark was set at arm time from the clock, and a note only arrives if it changed after the mark.
    const later = '2999-01-01T00:00:00Z';
    await fake.seed(
      note('note-deal', { title: 'Term sheet call', at: later, folders: ['Deals'], summary: 'Signed.' }),
      note('note-other', { title: 'Lunch', at: later, folders: ['Social'], summary: 'Sandwiches.' }),
    );
    const fired = await run(dir, 'run', '--poll', 'arrivals');
    assert.equal(fired.code, 0, fired.out);
    const runs = await ok('runs', lf(dir, ['runs']));
    assert.equal(runs.split('\n').filter((line) => line.includes('arrivals:arrivals')).length, 1, `one arrival, one run:\n${runs}`);
    const arrival = await shown(dir, 'arrivals');
    assert.equal(arrival.record.run?.status, 'completed', arrival.out);
    assert.equal(arrival.record.run?.returned?.value, 'Term sheet call: Signed.', arrival.out);
  } finally {
    await fake.stop();
  }
});
