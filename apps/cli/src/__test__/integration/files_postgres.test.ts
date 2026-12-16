// Files on a Postgres store, through `listen-fire run --store postgres://… --team <uuid>`: the files a run lends a
// component are the run's team's, not a fixed tenant. Team A stores a file through a component, reads it back in a
// later step, passes a File.from value and streams a vendor's file into the store and out again; team B, on the
// same database and the same project, is handed A's file value in each way a program or a module can name one.
// Needs a Postgres (pg.ts) and psql.

import '../no_module_process';
import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfSync, lfCommand } from '../example';
import { lf, ok } from '../interactive';
import { freshTeam, POSTGRES_URL, psql } from './pg';

const FIXTURES = resolve(__dirname, '../../../../../packages/module-kit/__test__/fixtures');
const KEEPER = resolve(__dirname, '../files_keeper_module');
const SECRET = 'TEAM A KEPT THESE BYTES';
const NOT_STORED = 'is not a stored document of this project';

const roots: string[] = [];
const servers: Server[] = [];
after(() => {
  for (const server of servers) server.close();
  for (const root of roots) rmSync(root, { recursive: true, force: true });
});

interface Project {
  dir: string;
  env: Record<string, string>;
}

const builds = new Map<string, string>();
function built(fixture: string): string {
  const known = builds.get(fixture);
  if (known !== undefined) return known;
  const wasm = execFileSync(process.execPath, [join(fixture, 'build.mjs')], { encoding: 'utf8' }).trim();
  builds.set(fixture, wasm);
  return wasm;
}

async function setUp(options: { module: string; fixture: string; wasm: string; reaches?: string[]; connect?: string }): Promise<Project> {
  const root = mkdtempSync(join(tmpdir(), 'lf-files-pg-'));
  roots.push(root);
  const modules = join(root, 'modules');
  mkdirSync(join(modules, options.module), { recursive: true });
  copyFileSync(built(options.fixture), join(modules, options.module, options.wasm));
  writeFileSync(join(modules, options.module, 'package.json'), JSON.stringify({ name: `@lf/${options.module}`, version: '0.0.0', lf: { component: options.wasm, reaches: options.reaches ?? [], capabilities: ['files'] } }));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
  const name = options.module.replace('-', '_');
  mkdirSync(join(dir, 'externals', name), { recursive: true });
  writeFileSync(join(dir, 'externals', name, 'lf-external.yaml'), `name: ${name}\ncomponent: "@lf/${options.module}"\n`);
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), '', { mode: 0o600 });
  const env = { LF_MODULES_DIR: modules };
  if (options.connect !== undefined) await ok(lf(dir, ['connect', name, '--yes', '--base-url', options.connect], { env }));
  await ok(lf(dir, ['credential', 'add', '--module', name, 'k1'], { answers: ['secret-token'], env }));
  return { dir, env };
}

function onTeam(team: string): string[] {
  return ['--store', POSTGRES_URL, '--team', team];
}

function inProject({ dir, env }: Project, args: string[]): { code: number; out: string } {
  const run = spawnSync(...lfCommand(args), { cwd: dir, env: { ...process.env, ...env, NODE_NO_WARNINGS: '1' }, encoding: 'utf8', timeout: 120_000 });
  return { code: run.status ?? -1, out: `${run.stdout}${run.stderr}` };
}

function program(options: { adapter: string; fn: string; body: string }): string {
  return `import { \`@lf/${options.adapter}\` as keeper } from adapters
import { k1 } from credentials

far = connect keeper using k1

function consume(f: <file>) {
  write far-[:Notes]-> { Text: "show:\${File.read(f)}" }
  return 1
}

function ${options.fn}(run: <manual-[:Invocations]->>) {
${options.body}
  return 1
}

listen to manual-[:Invocations]-> fire ${options.fn}
`;
}

function runs(project: Project, options: { adapter: string; team: string; fn: string; body: string }): { code: number; out: string } {
  writeFileSync(join(project.dir, 'movements', `${options.fn}.mvt`), program(options));
  return inProject(project, ['run', options.fn, ...onTeam(options.team)]);
}

/** What the module logged under `name`, one entry per line (`<module> <name>=<what the host answered>`). */
function logged(out: string, module: string, name: string): string[] {
  const marker = `${module} ${name}=`;
  return out.split('\n').flatMap((line) => {
    if (!line.includes(marker)) return [];
    try {
      const message: unknown = Reflect.get(JSON.parse(line), 'message');
      return typeof message === 'string' && message.startsWith(marker) ? [message.slice(marker.length)] : [];
    } catch {
      return [];
    }
  });
}

function literal(file: Record<string, unknown>): string {
  return JSON.stringify(file).replace(/"([A-Za-z_]+)":/g, '$1: ');
}

function onDisk(dir: string): string[] {
  try {
    return readdirSync(join(dir, '.lf/files/movement-files'), { withFileTypes: true, recursive: true })
      .filter((entry) => entry.isFile())
      .map((entry) => join(entry.parentPath, entry.name));
  } catch {
    return [];
  }
}

function fileRows(team: string): string[][] {
  return psql(`select file_id, kind from lf.stored_file where team_id = '${team}' order by file_id`);
}

function clearFiles(team: string): void {
  psql(`delete from lf.stored_file where team_id = '${team}'`);
}

function putAnswer(out: string): Record<string, unknown> & { source: { objectUri: string } } {
  const [answer] = logged(out, 'filekeeper', 'put');
  assert.ok(answer?.startsWith('ok:{'), out);
  return JSON.parse(answer.slice('ok:'.length));
}

const KEEP = { module: 'filekeeper', fixture: join(FIXTURES, 'filekeeper'), wasm: 'filekeeper.wasm' };

test('team A stores a file through a component, reads it in a later step, passes a File.from value; team B is refused A\'s file every way a file can be named', async () => {
  const a = freshTeam();
  const b = freshTeam();
  const project = await setUp(KEEP);
  const as = (team: string, fn: string, body: string) => runs(project, { adapter: 'filekeeper', team, fn, body });
  try {
    const made = as(a.team, 'chain', `  made = write far-[:Notes]-> { Text: "put:${SECRET}" }\n  write far-[:Notes]-> { Text: "read", Extra: made.Extra }`);
    assert.equal(made.code, 0, made.out);
    assert.deepEqual(logged(made.out, 'filekeeper', 'read'), [`ok:${SECRET}`], made.out);
    const typed = as(a.team, 'typed', '  write far-[:Notes]-> { Text: "read", Attachment: File.from("typed by a program", "text") }');
    assert.equal(typed.code, 0, typed.out);
    assert.deepEqual(logged(typed.out, 'filekeeper', 'read'), ['ok:typed by a program'], typed.out);
    const mine = fileRows(a.team);
    assert.ok(mine.length >= 1, `team A has no stored file row: ${JSON.stringify(mine)}`);
    assert.deepEqual(fileRows(b.team), []);
    const file = putAnswer(made.out);
    const uri = file.source.objectUri;
    assert.ok(uri.includes(a.team), `A's file is not under A's tenant: ${uri}`);

    // Team B names A's file in a typed value: refused, and A's bytes reach neither the module nor the operator.
    const guessed = as(b.team, 'steal', `  write far-[:Notes]-> { Text: "read", Extra: ${literal(file)} }`);
    const absent = as(b.team, 'absent', `  write far-[:Notes]-> { Text: "read", Extra: ${literal({ ...file, source: { store: 'document', objectUri: uri.replace(/[^/]+\/[^/]+$/, '0b7f0000-0000-4000-8000-0000000000aa/gone.txt') } })} }`);
    for (const ran of [guessed, absent]) {
      assert.ok(!ran.out.includes(SECRET), `team A's bytes reached team B: ${ran.out}`);
      assert.deepEqual(logged(ran.out, 'filekeeper', 'read').map((text) => text.startsWith('err:')), [true], ran.out);
    }
    assert.ok(logged(guessed.out, 'filekeeper', 'read')[0]?.includes(NOT_STORED), guessed.out);
    assert.deepEqual(fileRows(b.team), [], 'a refused read left a row of team B');
    // B is told the same of A's real file as of a file A never stored, apart from the address B typed: no answer says which exists.
    const withoutAddress = (out: string) => logged(out, 'filekeeper', 'read')[0]?.replace(/lf-files:\S+/g, '<address>');
    assert.equal(withoutAddress(guessed.out), withoutAddress(absent.out));
    assert.ok(withoutAddress(guessed.out)?.includes('<address>'), guessed.out);

    // B's module answers resolveFileRef with { stored } naming A's file.
    const planted = JSON.stringify(`plant:${JSON.stringify(file)}`);
    const resolved = as(b.team, 'resolve', `  write far-[:Notes]-> { Text: ${planted} }\n  far-[n:Notes WHERE n.Text == "foreign"]-> {\n    write far-[:Notes]-> { Text: "plain", Attachment: n.Attachment }\n  }`);
    assert.notEqual(resolved.code, 0, resolved.out);
    assert.ok(resolved.out.includes('answered resolveFileRef with a file this call did not store'), resolved.out);
    assert.ok(!resolved.out.includes(SECRET), resolved.out);

    console.log(`team B, A's file typed: ${logged(guessed.out, 'filekeeper', 'read')[0]}\nteam B, a file A never stored: ${logged(absent.out, 'filekeeper', 'read')[0]}\nteam B, its module answers A's file: ${resolved.out.split('\n').filter((line) => line.includes('resolveFileRef')).join(' | ')}`);
    // B fires with A's file value as an argument: nothing is fired.
    const fired = as(b.team, 'fire_it', `  write far-[:Notes]-> { Text: ${planted} }\n  far-[n:Notes WHERE n.Text == "foreign"]-> {\n    fire consume(n.Attachment)\n  }`);
    assert.notEqual(fired.code, 0, fired.out);
    assert.ok(fired.out.includes('answered resolveFileRef with a file this call did not store'), fired.out);
    assert.ok(!fired.out.includes(SECRET), fired.out);
    const drained = inProject(project, ['drain', '--until-idle', ...onTeam(b.team)]);
    assert.ok(!drained.out.includes(SECRET), drained.out);
    assert.deepEqual(logged(`${fired.out}\n${drained.out}`, 'filekeeper', 'show'), [], `a run of team B showed a file:\n${fired.out}\n${drained.out}`);
    console.log(`team B fires with A's file: code ${fired.code}: ${fired.out.split('\n').slice(0, 4).join(' | ')}`);
    assert.deepEqual(fileRows(b.team), []);

    // The collector: A's collection lists and deletes A's files only, B's own file stays.
    const bs = as(b.team, 'own', '  write far-[:Notes]-> { Text: "put:team b bytes" }');
    assert.equal(bs.code, 0, bs.out);
    const theirs = fileRows(b.team);
    assert.equal(theirs.length, 1, bs.out);
    // No run's saved values mention either file, so only the tenant keeps team B's file from team A's collection.
    psql(`delete from lf.trigger_run where team_id in ('${a.team}', '${b.team}')`);
    psql(`update lf.stored_file set stored_at = ${Date.now() - 30 * 3_600_000} where team_id in ('${a.team}', '${b.team}')`);
    const dry = inProject(project, ['files', 'collect', '--dry-run', ...onTeam(a.team)]);
    assert.equal(dry.code, 0, dry.out);
    assert.ok(!dry.out.includes(theirs[0]![0]!), `team A's collection lists team B's file:\n${dry.out}`);
    assert.equal(inProject(project, ['files', 'collect', ...onTeam(a.team)]).code, 0);
    psql(`update lf.stored_file set condemned_at = ${Date.now() - 2 * 3_600_000} where team_id = '${a.team}'`);
    const collected = inProject(project, ['files', 'collect', ...onTeam(a.team)]);
    assert.equal(collected.code, 0, collected.out);
    assert.ok(collected.out.includes(`tenant ${a.team}`) && !collected.out.includes(b.team), collected.out);
    assert.deepEqual(fileRows(b.team), theirs, 'team A\'s collection deleted a row of team B');
    assert.ok(onDisk(project.dir).some((path) => path.includes(b.team)), 'team A\'s collection deleted a file of team B');
  } finally {
    clearFiles(a.team);
    clearFiles(b.team);
    a.clear();
    b.clear();
  }
});

const BIG = 100_000;

async function vendor(): Promise<string> {
  const server = createServer((request, response) => {
    if (request.url === '/big') {
      response.writeHead(200, { 'content-length': String(BIG), 'content-type': 'application/octet-stream' });
      response.end(Buffer.alloc(BIG, 66));
    } else {
      request.resume();
      request.once('end', () => response.writeHead(200).end('{}'));
    }
  });
  servers.push(server);
  server.unref();
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  return `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
}

test('team A streams a vendor\'s file into the store and uploads it plain and as a form, on a Postgres store', async () => {
  const a = freshTeam();
  const base = await vendor();
  const project = await setUp({ module: 'files-keeper', fixture: KEEPER, wasm: 'fileskeeper.wasm', reaches: [new URL(base).host], connect: base });
  try {
    const ran = await new Promise<{ code: number; out: string }>((done) => {
      writeFileSync(join(project.dir, 'movements', 'keep.mvt'), program({ adapter: 'files_keeper', fn: 'keep', body: `  write far-[:Notes]-> { Text: "roundtrip:${base}" }` }));
      const [command, argv] = lfCommand(['run', 'keep', ...onTeam(a.team)]);
      const child = spawn(command, argv, { cwd: project.dir, env: { ...process.env, ...project.env, NODE_NO_WARNINGS: '1' } });
      let out = '';
      child.stdout.on('data', (data: Buffer) => (out += data.toString()));
      child.stderr.on('data', (data: Buffer) => (out += data.toString()));
      const limit = setTimeout(() => child.kill('SIGTERM'), 100_000);
      child.once('close', (code) => {
        clearTimeout(limit);
        done({ code: code ?? -1, out });
      });
    });
    assert.equal(ran.code, 0, ran.out);
    assert.deepEqual([logged(ran.out, 'fileskeeper', 'down'), logged(ran.out, 'fileskeeper', 'up'), logged(ran.out, 'fileskeeper', 'form')], [[`${BIG}`], ['200'], ['200']], ran.out);
    assert.equal(fileRows(a.team).length, 1);
    assert.equal(onDisk(project.dir).length, 1);
  } finally {
    clearFiles(a.team);
    a.clear();
  }
});
