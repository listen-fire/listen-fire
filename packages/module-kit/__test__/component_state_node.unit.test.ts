// A component that keeps state, run by the Node loader: each call is lent a
// handle over the state the caller says, and that handle ends with the call.
// The raw keeper (crates/module-component/tests/fixture/keeper) answers each
// `{ op, ... }` with what the handle said, so these mirror
// crates/module-component/tests/state.rs.

import { execFile } from 'node:child_process';
import path from 'node:path';
import { promisify } from 'node:util';

import { loadComponent, loadComponentModule } from '../component_host';
import type { ComponentLoading, LoadedComponent } from '../component_host';
import * as stateHost from '../component_state_host';
import type { ModuleLog } from '../define';
import { moduleContext, noCredential, refusingFiles, refusingKv } from '../in_process';
import { limitedModuleState, memoryModuleState } from '../module_state';
import type { ModuleStateCalls, StateAt } from '../module_state';
import { lendingFor, refusing } from '../state_lending';
import type { Lending } from '../state_lending';

jest.setTimeout(180_000);

const TENANT = 't';
const MODULE = '@lf/keeper';
const REPO = path.resolve(__dirname, '../../..');

const quiet = () => undefined;
const ctx = moduleContext({
  tenant: TENANT,
  credential: noCredential('no credential here'),
  log: { debug: quiet, info: quiet, warn: quiet, error: quiet },
  files: refusingFiles('no files here'),
  kv: refusingKv('no kv here'),
  validateResults: true,
});

/** A log whose lines a test reads; each is its own object, so each loading is its own instance. */
function keptLog(): ModuleLog & { lines: string[] } {
  const lines: string[] = [];
  const keep = (message: string) => void lines.push(message);
  return { lines, debug: keep, info: keep, warn: keep, error: keep };
}

const at = (stateId: string, module = MODULE): StateAt => ({ tenant: TENANT, stateId, module });

function lend(input: { store: ModuleStateCalls; stateId: string; method?: string }): Lending {
  return lendingFor({
    method: input.method ?? 'resolveEntity',
    origin: { kind: 'run', runId: 'r1' },
    credential: { name: 'c', stateId: input.stateId },
    place: { store: input.store, tenant: TENANT, module: MODULE },
  });
}

const call = (component: LoadedComponent, options: { asked: Record<string, unknown>; lending?: Lending }) =>
  component.call(ctx, { envelope: options.asked, ...(options.lending !== undefined ? { lending: options.lending } : {}) });

const keys = async (store: ModuleStateCalls, where: StateAt) => (await store.entries(where, '', undefined)).entries.map((entry) => entry.key);

const pause = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

let keeperWasm: string;
let kitKeeperWasm: string;
let helloWasm: string;

async function built(script: string): Promise<string> {
  // Built in a child process: the build is an ES module, which jest does not load.
  const { stdout } = await promisify(execFile)(process.execPath, [path.join(REPO, script)]);
  return stdout.trim();
}

const keeper = (options: ComponentLoading = {}) => loadComponent(keeperWasm, { declared: { package: MODULE, capabilities: ['state'] }, log: keptLog(), ...options });

beforeAll(async () => {
  keeperWasm = await built('crates/module-component/tests/fixture/keeper/build.mjs');
  kitKeeperWasm = await built('packages/module-kit/__test__/fixtures/keeper/build.mjs');
  helloWasm = await built('crates/module-component/tests/fixture/hello/build.mjs');
});

describe('loading', () => {
  it('says whether a component keeps state, and the package it was declared as', async () => {
    const before = process.memoryUsage().rss;
    const hello = await loadComponent(helloWasm);
    const afterHello = process.memoryUsage().rss;
    const kept = await keeper();
    const afterKeeper = process.memoryUsage().rss;
    console.log(`resident memory: hello added ${Math.round((afterHello - before) / 2 ** 20)} MB (with the loader's tools), the keeper ${Math.round((afterKeeper - afterHello) / 2 ** 20)} MB`);
    expect(kept.keepsState).toBe(true);
    expect(kept.package).toBe(MODULE);
    expect(hello.keepsState).toBe(false);
    expect(hello.package).toBeUndefined();
  });

  it('refuses a package whose capabilities disagree with what its component imports', async () => {
    await expect(loadComponent(kitKeeperWasm)).rejects.toThrow(
      'module "keeper" declares capabilities [] in its package, but its component imports [state]: rebuild it with the module kit, or correct lf.capabilities',
    );
    await expect(loadComponent(helloWasm, { declared: { package: '@lf/hello', capabilities: ['state'] } })).rejects.toThrow(
      'module "@lf/hello" declares capabilities [state] in its package, but its component imports []: rebuild it with the module kit, or correct lf.capabilities',
    );
  });

  it('refuses a component that imports the handle and exports both kinds of entry', async () => {
    const both = await built('packages/module-kit/__test__/fixtures/both/build.mjs');
    await expect(loadComponent(both, { declared: { package: MODULE, capabilities: ['state'] } })).rejects.toThrow(
      'the component imports lf:module/call-scope@0.1.0 and also exports lf:module/adapter@0.1.0; a module that keeps state exports only lf:module/scoped-adapter@0.1.0',
    );
  });

  it('refuses a capability this module-kit does not lend, before comparing', async () => {
    for (const capability of ['tools', 'connect']) {
      await expect(loadComponent(kitKeeperWasm, { declared: { package: MODULE, capabilities: ['state', capability] } })).rejects.toThrow(
        `lf.capabilities names "${capability}", which this module-kit does not lend (it lends: state, models, and files when the host is given a file store (fileStore))`,
      );
    }
  });
});

describe('each call is lent its own handle', () => {
  it('two calls at once on one instance each reach only their own state', async () => {
    const store = limitedModuleState(memoryModuleState());
    const component = await keeper();
    const [one, two] = await Promise.all([
      call(component, { asked: { op: 'set-get', key: 'k', value: '"one"', pauseMs: 200 }, lending: lend({ store, stateId: 's1' }) }),
      call(component, { asked: { op: 'set-get', key: 'k', value: '"two"', pauseMs: 50 }, lending: lend({ store, stateId: 's2' }) }),
    ]);
    expect(one).toBe('ok|ok:"one"');
    expect(two).toBe('ok|ok:"two"');
  });

  it("a write under a read lending is answered the lender's text, exactly", async () => {
    const store = limitedModuleState(memoryModuleState());
    const answer = await call(await keeper(), { asked: { op: 'set', key: 'k', value: '1' }, lending: lend({ store, stateId: 's1', method: 'describe' }) });
    expect(answer).toBe('err:module state is read only in a "describe" call');
  });

  it("a size refusal reaches the module as the handle's text, exactly", async () => {
    const store = limitedModuleState(memoryModuleState());
    const component = await keeper();
    const lending = () => lend({ store, stateId: 's1' });
    expect(await call(component, { asked: { op: 'set', key: 'é'.repeat(257), value: '1' }, lending: lending() })).toBe('err:a module state key is 1 to 512 bytes; this one is 514');
    expect(await call(component, { asked: { op: 'set', key: 'k', value: `"${'x'.repeat(262_143)}"` }, lending: lending() })).toBe(
      'err:the value of "k" is 262145 bytes; a module state value may be at most 262144 bytes',
    );
    expect(await keys(store, at('s1'))).toEqual([]);
  });

  it('a call with no lending is refused, and touches no store', async () => {
    expect(await call(await keeper(), { asked: { op: 'get', key: 'k' } })).toBe('err:this call lends no module state');
  });

  it('a call makes at most 1000 writes and 10000 reads', async () => {
    const store = limitedModuleState(memoryModuleState());
    const component = await keeper();
    expect(await call(component, { asked: { op: 'writes', n: 1001 }, lending: lend({ store, stateId: 's1' }) })).toBe('wrote 1000|err:this call made 1000 writes to module state, the most one call may');
    expect(await call(component, { asked: { op: 'reads', n: 10_001 }, lending: lend({ store, stateId: 's1' }) })).toBe('read 10000|err:this call made 10000 reads of module state, the most one call may');
  });

  it('a handle kept past its call refuses, and a later call reaches only its own state', async () => {
    const store = limitedModuleState(memoryModuleState());
    const component = await keeper();
    expect(await call(component, { asked: { op: 'keep' }, lending: lend({ store, stateId: 's1' }) })).toBe('kept');
    expect(await call(component, { asked: { op: 'use-kept' }, lending: lend({ store, stateId: 's2' }) })).toBe('err:this call has ended|err:this call has ended');
    expect(await call(component, { asked: { op: 'set-get', key: 'k', value: '3' }, lending: lend({ store, stateId: 's3' }) })).toBe('ok|ok:3');
    expect(await keys(store, at('s1'))).toEqual([]);
    expect(await keys(store, at('s2'))).toEqual([]);
    expect(await keys(store, at('s3'))).toEqual(['k']);
  });

  it('forty reads started at once are all answered', async () => {
    const store = limitedModuleState(memoryModuleState());
    const answer = await call(await keeper(), { asked: { op: 'at-once', n: 40, key: 'k' }, lending: lend({ store, stateId: 's1' }) });
    expect(answer.split(',')).toEqual(Array.from({ length: 40 }, () => 'ok:(unset)'));
  });
});

describe('the host alone says which state a call reaches', () => {
  it('an envelope naming another module and state id reaches only the lent state', async () => {
    const store = limitedModuleState(memoryModuleState());
    const answer = await call(await keeper(), { asked: { op: 'set', key: 'k', value: '1', module: '@lf/other', stateId: 'other', lf_state_id: 'other', settings: { lf_state_id: 'other' } }, lending: lend({ store, stateId: 's1' }) });
    expect(answer).toBe('ok');
    expect(await keys(store, at('s1'))).toEqual(['k']);
    expect(await keys(store, at('other'))).toEqual([]);
    expect(await keys(store, at('other', '@lf/other'))).toEqual([]);
    expect(await keys(store, at('s1', '@lf/other'))).toEqual([]);
  });

  it('a setting named lf_state_id never reaches the component', async () => {
    const answer = await call(await keeper(), { asked: { op: 'envelope', settings: { lf_state_id: 'x', LF_State_Id: 'y', region: 'eu' } }, lending: refusing('none') });
    const handed: { settings?: unknown } = JSON.parse(answer);
    expect(handed.settings).toEqual({ region: 'eu' });
  });
});

describe('every call has a time limit', () => {
  it('refuses a time limit that is not a whole number of milliseconds from 1 to 2147483647, at load', async () => {
    for (const bad of [0, -5, 1.5, Number.NaN, 2_147_483_648]) {
      await expect(keeper({ callDeadlineMs: bad })).rejects.toThrow(`callDeadlineMs must be a whole number of milliseconds from 1 to 2147483647; this is ${bad}`);
    }
    expect(await call(await keeper({ callDeadlineMs: 2_147_483_647 }), { asked: { op: 'echo' }, lending: lend({ store: limitedModuleState(memoryModuleState()), stateId: 's1' }) })).toBe('echo');
  });

  it('a call past its limit is answered so, its copy is stopped at once so the write it would make later never runs, and the next call is answered by a fresh copy', async () => {
    const store = limitedModuleState(memoryModuleState());
    const log = keptLog();
    const component = await keeper({ callDeadlineMs: 1000, log });
    const started = Date.now();
    await expect(call(component, { asked: { op: 'late-set', key: 'late', afterMs: 1500, answerAfterMs: 2000 }, lending: lend({ store, stateId: 's1' }) })).rejects.toThrow(
      'module "keeper" did not answer "handle" within 1s',
    );
    expect(Date.now() - started).toBeLessThan(2000);
    await pause(2500 - (Date.now() - started));
    expect(log.lines.filter((line) => line.startsWith('late-set'))).toEqual([]);
    expect(await keys(store, at('s1'))).toEqual([]);
    expect(await call(component, { asked: { op: 'echo' }, lending: lend({ store, stateId: 's1' }) })).toBe('echo');
  });

  it("a write a late call makes while a neighbour keeps its copy running is refused, and none runs after the copy is stopped", async () => {
    const store = limitedModuleState(memoryModuleState());
    const log = keptLog();
    const component = await keeper({ callDeadlineMs: 1000, log });
    const late = call(component, { asked: { op: 'late-set', key: 'late', afterMs: 1150, answerAfterMs: 5000 }, lending: lend({ store, stateId: 'l' }) }).catch((error: unknown) => error);
    const later = call(component, { asked: { op: 'late-set', key: 'later', afterMs: 2500, answerAfterMs: 5000 }, lending: lend({ store, stateId: 'l' }) }).catch((error: unknown) => error);
    await pause(300);
    // Answers about 1.25 s in: after the others are let go (1 s) and after the first's late write is due (1.15 s), within its own limit (1.3 s).
    const neighbour = call(component, { asked: { op: 'set-get', key: 'n', value: '1', pauseMs: 950 }, lending: lend({ store, stateId: 'n' }) });
    expect(await late).toMatchObject({ message: 'module "keeper" did not answer "handle" within 1s' });
    expect(await later).toMatchObject({ message: 'module "keeper" did not answer "handle" within 1s' });
    expect(await neighbour).toBe('ok|ok:1');
    await pause(1500);
    expect(log.lines.filter((line) => line.startsWith('late-set'))).toEqual(['late-set late: err:this call has ended']);
    expect(await keys(store, at('l'))).toEqual([]);
  });

  it('a module that never waits is answered the time limit, not its late answer, and the write it makes after the limit is refused', async () => {
    const store = limitedModuleState(memoryModuleState());
    const component = await keeper({ callDeadlineMs: 300 });
    await expect(call(component, { asked: { op: 'busy', key: 'after-busy', afterMs: 1000 }, lending: lend({ store, stateId: 's1' }) })).rejects.toThrow(
      'module "keeper" did not answer "handle" within 0.3s',
    );
    expect(await keys(store, at('s1'))).toEqual([]);
    expect(await call(component, { asked: { op: 'echo' }, lending: lend({ store, stateId: 's1' }) })).toBe('echo');
  });

  it('a module that computes past its limit without waiting, then answers, is answered the time limit', async () => {
    const component = await keeper({ callDeadlineMs: 300 });
    await expect(call(component, { asked: { op: 'spin', afterMs: 1000 }, lending: lend({ store: limitedModuleState(memoryModuleState()), stateId: 's1' }) })).rejects.toThrow(
      'module "keeper" did not answer "handle" within 0.3s',
    );
  });

  it('refuses a time limit that is not a whole number of milliseconds at load, from loadComponentModule as from loadComponent', async () => {
    for (const bad of [0, 1.5, 2_147_483_648]) {
      await expect(loadComponentModule(kitKeeperWasm, { declared: { package: MODULE, capabilities: ['state'] }, callDeadlineMs: bad })).rejects.toThrow(
        `callDeadlineMs must be a whole number of milliseconds from 1 to 2147483647; this is ${bad}`,
      );
    }
  });

  it('a component that keeps no state has the limit too', async () => {
    let answer: () => void = () => undefined;
    const held = new Promise<void>((done) => (answer = done));
    const hanging = moduleContext({
      tenant: TENANT,
      credential: noCredential('no credential here'),
      log: { debug: quiet, info: quiet, warn: quiet, error: quiet },
      files: refusingFiles('no files here'),
      kv: refusingKv('no kv here'),
      validateResults: true,
      fetch: async () => (await held, new Response('late')),
    });
    const hello = await loadComponent(helloWasm, { reaches: ['example.test'], callDeadlineMs: 500 });
    await expect(hello.call(hanging, { envelope: { url: 'https://example.test/' } })).rejects.toThrow('module "hello" did not answer "handle" within 0.5s');
    answer();
    expect(await hello.call(ctx, { envelope: { echo: 'after' } })).toBe('after');
  });

  it("an adapter's call that is let go takes its lent request with it, by the same loader as a role's", async () => {
    let sent: AbortSignal | null | undefined;
    const hanging = moduleContext({
      tenant: TENANT,
      credential: noCredential('no credential here'),
      log: { debug: quiet, info: quiet, warn: quiet, error: quiet },
      files: refusingFiles('no files here'),
      kv: refusingKv('no kv here'),
      validateResults: true,
      fetch: (_input, init) => {
        sent = init?.signal;
        // A fetch that honours its signal, as the platform's does: one that never settles keeps the module's task, and the runtime's timers, alive for good.
        return new Promise<Response>((_answered, fail) => init?.signal?.addEventListener('abort', () => fail(init.signal?.reason), { once: true }));
      },
    });
    const hello = await loadComponent(helloWasm, { reaches: ['example.test'], callDeadlineMs: 500 });
    const waiting = hello.call(hanging, { envelope: { url: 'https://example.test/' } });
    await pause(200);
    expect(sent?.aborted).toBe(false);
    await expect(waiting).rejects.toThrow('module "hello" did not answer "handle" within 0.5s');
    expect(sent?.aborted).toBe(true);
  });
});

describe('handles and instances', () => {
  const original = stateHost.callScope;

  function watchScopes() {
    const opened: stateHost.OpenHandle[] = [];
    const spy = jest.spyOn(stateHost, 'callScope').mockImplementation(() => {
      const scope = original();
      return {
        imports: scope.imports,
        open: (lending, deadlineAt) => {
          const handle = scope.open(lending, deadlineAt);
          opened.push(handle);
          return handle;
        },
      };
    });
    return { opened, spy };
  }

  afterEach(() => jest.restoreAllMocks());

  it('a call that traps closes its handle, and the next call gets a fresh handle on a fresh instance', async () => {
    const { opened, spy } = watchScopes();
    const store = limitedModuleState(memoryModuleState());
    const component = await keeper();
    expect(spy).toHaveBeenCalledTimes(1);
    await expect(call(component, { asked: { op: 'trap' }, lending: lend({ store, stateId: 's1' }) })).rejects.toThrow('module "keeper" crashed during "handle"');
    expect(opened).toHaveLength(1);
    await expect(opened[0].handle.get('k')).rejects.toBe('this call has ended');
    expect(await call(component, { asked: { op: 'set-get', key: 'k', value: '2' }, lending: lend({ store, stateId: 's1' }) })).toBe('ok|ok:2');
    expect(opened).toHaveLength(2);
    expect(spy).toHaveBeenCalledTimes(2);
    await expect(opened[0].handle.set('k', '1')).rejects.toBe('this call has ended');
  });

  it('a handle that cannot be opened is answered as a crash of that call, and the next call is answered', async () => {
    const store = limitedModuleState(memoryModuleState());
    let opens = 0;
    jest.spyOn(stateHost, 'callScope').mockImplementation(() => {
      const scope = original();
      return {
        imports: scope.imports,
        open: (lending, deadlineAt) => {
          opens += 1;
          if (opens === 1) throw new Error('no handle could be made');
          return scope.open(lending, deadlineAt);
        },
      };
    });
    const component = await keeper();
    await expect(call(component, { asked: { op: 'echo' }, lending: lend({ store, stateId: 's1' }) })).rejects.toThrow('module "keeper" crashed during "handle"');
    expect(await call(component, { asked: { op: 'echo' }, lending: lend({ store, stateId: 's1' }) })).toBe('echo');
  });

  it('two components loaded in one process each make their own call scope', async () => {
    const { spy } = watchScopes();
    const first = await keeper();
    const second = await keeper();
    expect(first).not.toBe(second);
    expect(spy).toHaveBeenCalledTimes(2);
    // Nothing about a call tells two scopes from one: the process's turns are
    // shared by design, so a call waiting in one component holds turns the other's
    // calls queue for either way. Only the count of scopes made can be seen.
  });
});
