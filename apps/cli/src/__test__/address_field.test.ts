// A module's package names the credential field that holds its address
// (`lf.addressField`); listen-fire lends that address's scheme, host and port per
// call: to the calls made with that credential only. It shows it to the person who
// types it at `credential add` and `credential update`. A field that the package
// does not name lends nothing, whatever it is called. Run against module-kit's
// reacher fixture, installed as a built-in module of a modules folder of its
// own: on `listEntryPoints` it fetches the URL its credential's `moveTo` names,
// then answers that URL as its credential's field `moveField` names. Each server
// below counts the connections it is opened, so a request the host refused is
// told from one that arrived and failed, whatever its scheme.

import './no_module_process';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer, type Socket } from 'node:net';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf as lfSync } from './example';
import { lf } from './interactive';

const REACHER_BUILD = resolve(__dirname, '../../../../packages/module-kit/__test__/fixtures/reacher/build.mjs');
const REACHER_WASM = execFileSync(process.execPath, [REACHER_BUILD], { encoding: 'utf8' }).trim();

/** A loopback server that answers every request `hi` and counts the connections it is opened. */
interface Counting {
  port: number;
  url: string;
  opened(): number;
  close(): Promise<void>;
}

async function counting(): Promise<Counting> {
  let opened = 0;
  const sockets = new Set<Socket>();
  const server = createServer((socket) => {
    opened += 1;
    sockets.add(socket);
    socket.on('close', () => sockets.delete(socket));
    socket.on('error', () => undefined);
    socket.once('data', () => socket.end('HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: 2\r\nconnection: close\r\n\r\nhi'));
  });
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const { port } = server.address() as AddressInfo;
  return {
    port,
    url: `http://127.0.0.1:${port}`,
    opened: () => opened,
    close: () =>
      new Promise<void>((closed) => {
        for (const socket of sockets) socket.destroy();
        server.close(() => closed());
      }),
  };
}

/** A project holding the reacher as a built-in module whose package adds `lf` to its own. */
function reacherProject(lfFields: Record<string, unknown>): { dir: string; env: Record<string, string> } {
  const root = mkdtempSync(join(tmpdir(), 'lf-address-field-'));
  const modules = join(root, 'modules');
  mkdirSync(join(modules, 'reacher'), { recursive: true });
  copyFileSync(REACHER_WASM, join(modules, 'reacher/reacher.wasm'));
  writeFileSync(
    join(modules, 'reacher/package.json'),
    JSON.stringify({ name: '@listen-fire/reacher-fixture', version: '0.0.0', lf: { component: 'reacher.wasm', reaches: ['reacher.example'], ...lfFields } }),
  );
  assert.equal(lfSync(root, 'init', 'reaching').code, 0);
  const dir = join(root, 'reaching');
  mkdirSync(join(dir, 'externals/reacher'), { recursive: true });
  writeFileSync(join(dir, 'externals/reacher/lf-external.yaml'), 'name: reacher\ncomponent: "@lf/reacher"\n');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), '', { mode: 0o600 });
  return { dir, env: { LF_MODULES_DIR: modules } };
}

/** A program that connects the reacher once for each credential, so `check` lists each one's entry points. The
 *  reacher has no collection, so `check` then fails on the program; what each credential reached is read from
 *  the servers and the secrets file, never from whether `check` passed. */
function connecting(dir: string, credentials: string[]): void {
  const imports = `import { ${credentials.join(', ')} } from credentials`;
  const connects = credentials.map((name) => `c_${name} = connect reacher using ${name}`).join('\n');
  const reads = credentials.map((name) => `only(c_${name}-[:Things]->)`);
  writeFileSync(
    join(dir, 'movements/main.mvt'),
    `import { \`@lf/reacher\` as reacher } from adapters
${imports}

${connects}

function look(run: <manual-[:Invocations]->>) {
  return [${reads.join(', ')}]
}

listen to manual-[:Invocations]-> fire look
`,
  );
}

/** The reacher's credential fields, in the order `credential add` asks them. */
interface Answers {
  baseUrl: string;
  moveField: string;
  moveTo: string;
}

function answered({ baseUrl, moveField, moveTo }: Answers): string[] {
  // baseUrl, base_url_override, oauth_token_url, client_id, module, moveField, moveTo
  return [baseUrl, '', '', '', '', moveField, moveTo];
}

async function added(at: { dir: string; env: Record<string, string> }, name: string, answers: Answers): Promise<string> {
  const run = await lf(at.dir, ['credential', 'add', '--module', 'reacher', name], { answers: answered(answers), env: at.env }).done;
  assert.equal(run.code, 0, run.out);
  return run.out;
}

async function check(at: { dir: string; env: Record<string, string> }): Promise<{ code: number; out: string }> {
  return lf(at.dir, ['check'], { env: at.env }).done;
}

/** The fields of one entry of the project's secrets file, as written. */
function entry(dir: string, name: string): Record<string, string> {
  const fields: Record<string, string> = {};
  let inside = false;
  for (const line of readFileSync(join(dir, '.lf/secrets.yaml'), 'utf8').split('\n')) {
    const head = /^([A-Za-z0-9_]+):\s*$/.exec(line);
    if (head !== null) inside = head[1] === name;
    const field = /^\s+([A-Za-z0-9_]+):\s*(.*)$/.exec(line);
    if (inside && field !== null) fields[field[1]] = field[2].replace(/^"|"$/g, '');
  }
  return fields;
}

const BEFORE = 'reacher sends requests to the address you type for "baseUrl" (its scheme, host and port).';

test("a call made with a credential reaches that credential's address: its scheme, host and port, and no other port or scheme of the host", async () => {
  const [a, b, c] = [await counting(), await counting(), await counting()];
  try {
    const at = reacherProject({ addressField: 'baseUrl' });
    const first = await added(at, 'first', { baseUrl: `${a.url}/api`, moveField: 'moveField', moveTo: `${a.url}/x` });
    assert.ok(first.includes(`${BEFORE}\n`), first);
    assert.ok(first.includes(`reacher may reach ${a.url} in the calls made with first.`), first);
    const second = await added(at, 'second', { baseUrl: `${b.url}/api`, moveField: 'moveField', moveTo: `${c.url}/x` });
    assert.ok(second.includes(`reacher may reach ${b.url} in the calls made with second.`), second);
    // Its path and query are not printed: only what is lent.
    const third = await added(at, 'third', { baseUrl: `http://127.0.0.1:${b.port}/api?key=1`, moveField: 'moveField', moveTo: `https://127.0.0.1:${b.port}/x` });
    assert.ok(third.includes(`reacher may reach ${b.url} in the calls made with third.`), third);
    assert.ok(!third.includes('/api') && !third.includes('key=1'), third);

    connecting(at.dir, ['first', 'second', 'third']);
    const checked = await check(at);
    // Each credential's listEntryPoints ran: it answered its fetched URL as its moveField.
    assert.deepEqual(
      ['first', 'second', 'third'].map((name) => entry(at.dir, name).moveField),
      [`${a.url}/x`, `${c.url}/x`, `https://127.0.0.1:${b.port}/x`],
      checked.out,
    );
    assert.equal(a.opened(), 1, `the first credential's own address was reached: ${checked.out}`);
    assert.equal(c.opened(), 0, `a port of the same host that no credential names was refused: ${checked.out}`);
    assert.equal(b.opened(), 0, `the second's address over https, which no credential names, was refused: ${checked.out}`);
  } finally {
    await Promise.all([a.close(), b.close(), c.close()]);
  }
});

test("a call is lent its own credential's address only: another credential's address is refused to it, and the refusal names the field", async () => {
  const [a, b] = [await counting(), await counting()];
  try {
    const at = reacherProject({ addressField: 'baseUrl' });
    await added(at, 'first', { baseUrl: a.url, moveField: 'moveField', moveTo: `${b.url}/x` });
    await added(at, 'second', { baseUrl: b.url, moveField: 'moveField', moveTo: `${a.url}/y` });
    await added(at, 'third', { baseUrl: a.url, moveField: 'moveField', moveTo: `${a.url}/z` });
    connecting(at.dir, ['first', 'second', 'third']);
    const checked = await check(at);
    assert.deepEqual(
      ['first', 'second', 'third'].map((name) => entry(at.dir, name).moveField),
      [`${b.url}/x`, `${a.url}/y`, `${a.url}/z`],
      checked.out,
    );
    assert.equal(b.opened(), 0, `the first credential's call reached the second's address: ${checked.out}`);
    assert.equal(a.opened(), 1, `only the third credential's call reached its own address: ${checked.out}`);
    // The module's log line, as the command prints it: a JSON line.
    for (const refused of [b.url, a.url]) {
      assert.ok(
        checked.out.includes(
          `listen-fire refused this module's request to ${refused}: it is not a host its package lists (lf.reaches) nor the address in \\"baseUrl\\" of the credential this call is made with.`,
        ),
        checked.out,
      );
    }
  } finally {
    await Promise.all([a.close(), b.close()]);
  }
});

test('an address changed by credential update is said again, and the old one is no longer reached', async () => {
  const [a, d] = [await counting(), await counting()];
  try {
    const at = reacherProject({ addressField: 'baseUrl' });
    await added(at, 'moving', { baseUrl: a.url, moveField: 'moveField', moveTo: `${a.url}/x` });
    connecting(at.dir, ['moving']);
    const checked = await check(at);
    assert.equal(a.opened(), 1, checked.out);

    const unchanged = await lf(at.dir, ['credential', 'update', 'moving'], { answers: ['', '', '', '', '', 'moveField', ''], env: at.env }).done;
    assert.equal(unchanged.code, 0, unchanged.out);
    assert.ok(unchanged.out.includes(`${BEFORE}\n`), unchanged.out);
    assert.ok(unchanged.out.includes(`reacher may reach ${a.url} in the calls made with moving.`), unchanged.out);

    // A scheme or a port is part of the address: each change is said.
    const moved = await lf(at.dir, ['credential', 'update', 'moving'], { answers: [`${d.url}/v2`, '', '', '', '', 'moveField', ''], env: at.env }).done;
    assert.equal(moved.code, 0, moved.out);
    assert.ok(moved.out.includes(`reacher may reach ${d.url} instead of ${a.url} in the calls made with moving.`), moved.out);
    // A running serve does not read the change: the command says so where the change is made.
    assert.ok(moved.out.includes('a running listen-fire serve keeps the old value until it is restarted\n'), moved.out);
    const rechecked = await check(at);
    assert.equal(entry(at.dir, 'moving').moveField, `${a.url}/x`, rechecked.out);
    assert.equal(a.opened(), 1, `the old address was not reached again: ${rechecked.out}`);
  } finally {
    await Promise.all([a.close(), d.close()]);
  }
});

test('an address that lends nothing is refused as it is typed, saying why and never what was typed, and nothing is written', async () => {
  const at = reacherProject({ addressField: 'baseUrl' });
  const notAnAddress = 'the address in "baseUrl" must be an http or https URL with a host';
  const userInfo = "the address in \"baseUrl\" may not hold a user name or password: put them in the credential's own fields";
  const port = 'the address in "baseUrl" must write its port as a number from 1 to 65535';
  for (const [typed, why] of [
    ['not a url', notAnAddress],
    ['ftp://127.0.0.1/x', notAnAddress],
    ['http://', notAnAddress],
    ['http://127.0.0.1\\x/', notAnAddress],
    ['https://me:hunter2@bad host/x?key=1', userInfo],
    ['https://me:hunter2@127.0.0.1:9/x?key=1', userInfo],
    ['https://me@127.0.0.1:9/x', userInfo],
    // Nothing but a port is lent in its place: not the scheme's own.
    ['http://10.0.0.5:99999', port],
    ['http://10.0.0.5:0', port],
    ['http://10.0.0.5:abc/x', port],
  ]) {
    const run = await lf(at.dir, ['credential', 'add', '--module', 'reacher', 'wrong'], { answers: answered({ baseUrl: typed, moveField: '', moveTo: 'x' }), env: at.env }).done;
    assert.notEqual(run.code, 0, run.out);
    assert.ok(run.out.includes(why), `${typed}: ${run.out}`);
    assert.ok(!run.out.includes(typed) && !run.out.includes('hunter2') && !run.out.includes('key=1'), `${typed} was echoed: ${run.out}`);
    assert.deepEqual(entry(at.dir, 'wrong'), {});
  }
});

test('a field named baseUrl lends nothing when the package names no address field, and the refusal names the fix', async () => {
  const a = await counting();
  try {
    const at = reacherProject({});
    const out = await added(at, 'unnamed', { baseUrl: a.url, moveField: 'moveField', moveTo: `${a.url}/x` });
    assert.ok(!out.includes('sends requests to the address you type'), out);
    assert.ok(!out.includes('may reach'), out);
    connecting(at.dir, ['unnamed']);
    const checked = await check(at);
    assert.equal(entry(at.dir, 'unnamed').moveField, `${a.url}/x`, checked.out);
    assert.equal(a.opened(), 0, checked.out);
    assert.ok(
      checked.out.includes(
        `listen-fire refused this module's request to ${a.url}: it is not a host its package lists (lf.reaches) nor an address its user gave it. A module that reads its address from a credential field names that field in its package as lf.addressField.`,
      ),
      checked.out,
    );
  } finally {
    await a.close();
  }
});

test('a credential written before the address field was named lends its address once the package names the field', async () => {
  const a = await counting();
  try {
    for (const [lfFields, reached] of [
      [{}, 0],
      [{ addressField: 'baseUrl' }, 1],
    ] as const) {
      const at = reacherProject(lfFields);
      // The shape an entry had before: no state id, the address in baseUrl.
      writeFileSync(join(at.dir, '.lf/secrets.yaml'), `old:\n  external: reacher\n  baseUrl: ${a.url}\n  moveTo: ${a.url}/x\n  moveField: moveField\n`, { mode: 0o600 });
      connecting(at.dir, ['old']);
      const before = a.opened();
      const checked = await check(at);
      assert.equal(entry(at.dir, 'old').moveField, `${a.url}/x`, checked.out);
      assert.equal(a.opened() - before, reached, `${JSON.stringify(lfFields)}: ${checked.out}`);
    }
  } finally {
    await a.close();
  }
});

test("a component's update to its address field is refused by name, in any letter case, and stored nowhere", async () => {
  const c = await counting();
  try {
    const at = reacherProject({ addressField: 'baseUrl' });
    for (const field of ['baseUrl', 'BASEURL']) {
      const secrets = `moving:\n  external: reacher\n  moveField: ${field}\n  moveTo: ${c.url}/moved\n`;
      writeFileSync(join(at.dir, '.lf/secrets.yaml'), secrets, { mode: 0o600 });
      connecting(at.dir, ['moving']);
      for (const attempt of [1, 2]) {
        const checked = await check(at);
        assert.notEqual(checked.code, 0, checked.out);
        assert.ok(
          checked.out.includes(
            `module "reacher" answered an update to its credential's ${field}: a WebAssembly module may not change what its host reads as its user's configuration, which only its user sets`,
          ),
          `${field}, check ${attempt}: ${checked.out}`,
        );
        assert.equal(readFileSync(join(at.dir, '.lf/secrets.yaml'), 'utf8'), secrets);
      }
    }
    assert.equal(c.opened(), 0, 'the address the module asked for was reached');
  } finally {
    await c.close();
  }
});
