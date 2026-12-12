// What happens to a random draw made as a WebAssembly module loads. The
// component's top level runs once, when it is built, and what it made then is
// in every instance of that build, so a draw there must never reach a file.
// Each fixture in `fixtures/loaddraw` draws as it loads in one way and is
// built with the kit's own component build (in a child process: the build is
// an ES module, which jest does not load), then loaded twice with the kit's own
// loader. What each way comes to is pinned here, and `docs/writing-a-module.md`
// says only this.

import { execFile } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';

import { PROTOCOL_VERSION } from 'engine-contracts';
import { z } from 'zod';

import { loadComponent } from '../component_host';
import { moduleContext, noCredential, refusingFiles, refusingKv } from '../in_process';

jest.setTimeout(180_000);

const quiet = () => undefined;
const ctx = moduleContext({
  tenant: 't',
  credential: noCredential('no credential here'),
  log: { debug: quiet, info: quiet, warn: quiet, error: quiet },
  files: refusingFiles('no files here'),
  kv: refusingKv('no kv here'),
  validateResults: true,
});

const Built = z.union([z.object({ built: z.number() }), z.object({ failed: z.array(z.string()) })]);
const Report = z.object({
  drawn: z.string().optional(),
  refused: z.string().optional(),
  tried: z.array(z.string()).optional(),
  loadWait: z.string().optional(),
  callWait: z.string().optional(),
});

let folder: string;

beforeAll(() => {
  folder = mkdtempSync(path.join(tmpdir(), 'lf-loaddraw-'));
});

afterAll(() => {
  rmSync(folder, { recursive: true, force: true });
});

/** The fixture's build: where it wrote the component, or what it failed with. */
async function build(variant: string): Promise<{ built: string } | { failed: string }> {
  const out = path.join(folder, `${variant}.wasm`);
  const { stdout } = await promisify(execFile)(process.execPath, [path.join(__dirname, 'fixtures/loaddraw/build.mjs'), variant, out]);
  const result = Built.parse(JSON.parse(stdout));
  return 'built' in result ? { built: out } : { failed: result.failed.join('\n') };
}

/** What the module answers after it has loaded, as two instances of one build do. */
async function reports(file: string): Promise<[z.infer<typeof Report>, z.infer<typeof Report>]> {
  const answers: Array<z.infer<typeof Report>> = [];
  // The loader keeps one instance per file and allowed hosts, so two lists of hosts are two instances.
  for (const reaches of [['first.example'], ['second.example']]) {
    const component = await loadComponent(file, { reaches });
    const envelope = { protocolVersion: PROTOCOL_VERSION, cacheScopeId: 's', method: 'invokePlugin', params: { name: 'report', config: {}, extractedContext: {} } };
    const answer = JSON.parse(await component.call(ctx, { envelope, method: 'invokePlugin' }));
    expect(answer.ok).toBe(true);
    answers.push(Report.parse(JSON.parse(answer.result.data.value)));
  }
  return [answers[0], answers[1]];
}

describe('a draw as the top level runs', () => {
  test('that is not caught fails the build, and the error names the draw and says to draw inside a call', async () => {
    const result = await build('direct');
    expect(result).toEqual({ failed: expect.stringMatching(/crypto\.randomUUID was called as the module loads\..*Draw it inside a call\./s) });
  });

  test('that the module catches builds; both instances answer the refusal and neither has a value', async () => {
    const result = await build('direct_caught');
    if (!('built' in result)) throw new Error(`the build failed: ${result.failed}`);
    const [first, second] = await reports(result.built);
    expect(first).toEqual({ refused: expect.stringMatching(/^crypto\.randomUUID was called as the module loads/) });
    expect(second).toEqual(first);
  });
});

describe('a draw inside a promise callback scheduled as the module loads', () => {
  // The callback does not run while the component is built: it runs once the
  // instance's first call has started, so it draws fresh in each instance and
  // nothing is baked in. A draw there is never refused.
  test.each(['promise', 'promise_caught'])('%s: builds, and each instance draws its own value, never refused', async (variant) => {
    const result = await build(variant);
    if (!('built' in result)) throw new Error(`the build failed: ${result.failed}`);
    const [first, second] = await reports(result.built);
    expect(first.refused).toBeUndefined();
    expect(second.refused).toBeUndefined();
    expect(first.drawn).toMatch(/^[0-9a-f]{8}-/);
    expect(second.drawn).toMatch(/^[0-9a-f]{8}-/);
    expect(first.drawn).not.toBe(second.drawn);
  });
});

describe('a draw inside a setTimeout callback scheduled as the module loads', () => {
  // The build fails before any draw: a timer cannot be set while the
  // component is built, whatever its callback does.
  test.each(['timer', 'timer_caught'])('%s: fails the build, because setTimeout needs a call', async (variant) => {
    const result = await build(variant);
    expect(result).toEqual({ failed: expect.stringMatching(/operation requires an active async call.*at setTimeout/s) });
  });
});

describe('module code that tries to turn draws on as the module loads', () => {
  // Draws are let through only from a call the host made. The kit asks the
  // runtime for one, through the runtime's own import, each time it is to let
  // draws through, so nothing module code can reach or hand in turns them on.
  test.each([
    ['start_deep', 'importing startDrawing from the kit and calling it'],
    ['handle_early', "calling the component's handle"],
    ['random_first', "importing the kit's random file before anything else of the kit, then calling startDrawing"],
  ])('%s, %s: the draw is still refused, in both instances', async (variant) => {
    const result = await build(variant);
    if (!('built' in result)) throw new Error(`the build failed: ${result.failed}`);
    const [first, second] = await reports(result.built);
    expect(first).toEqual({ refused: expect.stringMatching(/^crypto\.randomUUID was called as the module loads/) });
    expect(second).toEqual(first);
  });

  test('names: every exported name of the random file, and the runtime\'s own wait, tried at load; the draw is still refused', async () => {
    const result = await build('names');
    if (!('built' in result)) throw new Error(`the build failed: ${result.failed}`);
    const [first, second] = await reports(result.built);
    // The names are listed here so that adding an export means deciding what it may do.
    expect(first.tried?.[0]).toBe('names: ComponentCrypto,ComponentDOMException,MOST_RANDOM_BYTES,componentMathRandom,startDrawing');
    // Nothing can be replaced: not an export, not the runtime's wait. Names that are not exported are not there to call.
    expect(first.tried?.filter((line) => /^(assign|define|call) /.test(line) && !line.endsWith(': TypeError'))).toEqual([]);
    expect(first.refused).toMatch(/^crypto\.randomUUID was called as the module loads/);
    expect(first.drawn).toBeUndefined();
    expect(second).toEqual(first);
  });
});

describe('what the kit asks the runtime, pinned against the builder', () => {
  // The kit tells a call the host made from the build by a wait of no time: the
  // runtime throws outside a call and answers a Promise inside one. This is the
  // builder's behaviour as built here (componentize-qjs, not documented); a
  // newer builder that answers otherwise fails this test.
  test('probe_shape: a wait as the module loads throws "operation requires an active async call"; inside a call it answers a Promise that resolves', async () => {
    const result = await build('probe_shape');
    if (!('built' in result)) throw new Error(`the build failed: ${result.failed}`);
    const [first] = await reports(result.built);
    expect(first.loadWait).toBe('threw TypeError: operation requires an active async call');
    expect(first.callWait).toBe('answered a Promise, which resolved');
  });
});
