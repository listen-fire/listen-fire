// What a call is lent, decided by its method, where it is made and the
// credential it carries. The cases in the shared file are read by listen-fire's
// own table too (crates/lf/src/state_lending.rs), so the two cannot differ on them.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { currentCallOrigin, inCallOrigin, lendingFor, refusing, STATE_USE, stateUse } from '../state_lending';
import type { CallOrigin, Lending } from '../state_lending';
import { limitedModuleState, memoryModuleState } from '../module_state';

interface LendingCase {
  method: string;
  origin: 'run' | 'arrival' | 'command';
  credential: 'with-id' | 'none';
  lent: 'readWrite' | 'read' | 'nothing';
  why?: string;
}

function readCases(): LendingCase[] {
  const parsed: unknown = JSON.parse(readFileSync(join(__dirname, 'fixtures', 'state_lending_cases.json'), 'utf8'));
  if (!Array.isArray(parsed)) throw new Error('the case file is not a list');
  return parsed.map((entry: unknown) => {
    const found = Object(entry);
    const { method, origin, credential, lent, why } = found;
    const known = <T extends string>(value: unknown, allowed: readonly T[]): T => {
      const match = allowed.find((each) => each === value);
      if (match === undefined) throw new Error(`the case file names ${String(value)}, not one of ${allowed.join(', ')}`);
      return match;
    };
    return {
      method: String(method),
      origin: known(origin, ['run', 'arrival', 'command'] as const),
      credential: known(credential, ['with-id', 'none'] as const),
      lent: known(lent, ['readWrite', 'read', 'nothing'] as const),
      ...(typeof why === 'string' ? { why } : {}),
    };
  });
}

const store = limitedModuleState(memoryModuleState());
const place = { store, tenant: 't1', module: '@lf/keeper' };
const STATE_ID = '3f1c2b8e-0000-4000-8000-000000000001';

const originOf = (origin: LendingCase['origin']): CallOrigin => {
  switch (origin) {
    case 'run':
      return { kind: 'run', runId: 'run-1' };
    case 'arrival':
      return { kind: 'arrival' };
    case 'command':
      return { kind: 'command' };
    default:
      return origin satisfies never;
  }
};

const lend = (options: { method: string; origin: CallOrigin | undefined; stateId?: string | undefined; credential?: boolean; place?: typeof place | undefined }): Lending =>
  lendingFor({
    method: options.method,
    origin: options.origin,
    credential: options.credential === false ? undefined : { name: 'k1', stateId: 'stateId' in options ? options.stateId : STATE_ID },
    place: 'place' in options ? options.place : place,
  });

const refusedBecause = (lending: Lending): string => {
  if (lending.state.kind !== 'refused') throw new Error(`lent ${lending.state.kind}`);
  return lending.state.why;
};

describe('the cases both hosts read', () => {
  const cases = readCases();

  it('has cases', () => {
    expect(cases.length).toBeGreaterThan(30);
  });

  it.each(cases.map((each) => [`${each.method} under ${each.origin}, credential ${each.credential}`, each] as const))('%s', (_label, each) => {
    const lending = lend({ method: each.method, origin: originOf(each.origin), credential: each.credential === 'with-id' });
    switch (each.lent) {
      case 'readWrite':
        expect(lending.state.kind).toBe('readWrite');
        break;
      case 'read':
        if (lending.state.kind !== 'read') throw new Error(`lent ${lending.state.kind}`);
        expect(lending.state.writesRefused).toBe(each.why);
        break;
      case 'nothing':
        expect(refusedBecause(lending)).toBe(each.why);
        break;
      default:
        each.lent satisfies never;
    }
  });
});

describe('what only Node says', () => {
  it('a call whose origin nobody gave is lent nothing, by name', () => {
    expect(refusedBecause(lend({ method: 'getRelated', origin: undefined }))).toBe('this host did not say where the "getRelated" call is made, so it lends no module state');
  });

  it('a method lent nothing is refused as that first, even with no origin', () => {
    expect(refusedBecause(lend({ method: 'checkInbound', origin: undefined }))).toBe('module state is not lent to a "checkInbound" call');
  });

  it('a credential with no state id is named, with where its id comes from', () => {
    expect(refusedBecause(lend({ method: 'getRelated', origin: { kind: 'run', runId: 'run-1' }, stateId: undefined }))).toBe(
      'credential "k1" has no state id, so it keeps no module state: the host that keeps the credential gives it one, in its field lf_state_id',
    );
    expect(refusedBecause(lend({ method: 'getRelated', origin: { kind: 'run', runId: 'run-1' }, stateId: '' }))).toContain('has no state id');
  });

  it('a host that keeps no store lends none', () => {
    expect(refusedBecause(lend({ method: 'getRelated', origin: { kind: 'run', runId: 'run-1' }, place: undefined }))).toBe('this host keeps no module state');
  });

  it('a refusal inside a run still names the run, and one outside names none', () => {
    expect(lend({ method: 'checkInbound', origin: { kind: 'run', runId: 'run-1' } }).run).toBe('run-1');
    expect(lend({ method: 'checkInbound', origin: { kind: 'arrival' } }).run).toBeUndefined();
    expect(refusing('no').run).toBeUndefined();
    expect(refusedBecause(refusing('no'))).toBe('no');
  });

  it('read and write binds the tenant, the state id, the module and the run', () => {
    const lending = lend({ method: 'createRecord', origin: { kind: 'run', runId: 'run-1' } });
    if (lending.state.kind !== 'readWrite') throw new Error(`lent ${lending.state.kind}`);
    expect(lending.state.place.at).toEqual({ tenant: 't1', stateId: STATE_ID, module: '@lf/keeper' });
    expect(lending.state.place.store).toBe(store);
    expect(lending.run).toBe('run-1');
  });

  it('read only binds the same place', () => {
    const lending = lend({ method: 'describe', origin: { kind: 'command' } });
    if (lending.state.kind !== 'read') throw new Error(`lent ${lending.state.kind}`);
    expect(lending.state.place.at).toEqual({ tenant: 't1', stateId: STATE_ID, module: '@lf/keeper' });
    expect(lending.run).toBeUndefined();
  });
});

describe('the table', () => {
  it('lends nothing to a text that is not a method, and to names an object inherits', () => {
    expect(stateUse('fooBar')).toBe('nothing');
    expect(stateUse('constructor')).toBe('nothing');
    expect(stateUse('getRelated')).toBe('readWrite');
    expect(stateUse('describe')).toBe('read');
    expect(Object.keys(STATE_USE)).toHaveLength(31);
  });

  it('lends nothing to runPeriodic, a method Node has and listen-fire does not', () => {
    expect(stateUse('runPeriodic')).toBe('nothing');
  });
});

describe('where a call is made', () => {
  it('stays with the call that was started there, and leaks to none else', async () => {
    const later = inCallOrigin({ kind: 'run', runId: 'r' }, () => new Promise((done) => setTimeout(done, 20)).then(() => currentCallOrigin()));
    const arrival = inCallOrigin({ kind: 'arrival' }, async () => currentCallOrigin());
    expect(await arrival).toEqual({ kind: 'arrival' });
    expect(await later).toEqual({ kind: 'run', runId: 'r' });
    expect(currentCallOrigin()).toBeUndefined();
  });

  it('an arrival judged on an adapter while a run calls it is told apart', async () => {
    const seen: Array<CallOrigin | undefined> = [];
    const inRun = inCallOrigin({ kind: 'run', runId: 'r' }, async () => {
      await new Promise((done) => setTimeout(done, 5));
      seen.push(currentCallOrigin());
    });
    await inCallOrigin({ kind: 'arrival' }, async () => {
      seen.push(currentCallOrigin());
    });
    await inRun;
    expect(seen).toEqual([{ kind: 'arrival' }, { kind: 'run', runId: 'r' }]);
  });
});

describe('an origin whose kind is not one of the three', () => {
  // Parsed from text, as an embedder in plain JavaScript or one reading a queue message would have it.
  const misspelt = ['{"kind":"operator"}', '{"kind":"Run","runId":"r"}', '{"kind":"arrival "}', '{}'].map((text): CallOrigin => JSON.parse(text));

  it.each(misspelt)('is lent nothing, by the text for a call whose origin nobody gave: %j', (origin) => {
    expect(refusedBecause(lend({ method: 'describe', origin }))).toBe('this host did not say where the "describe" call is made, so it lends no module state');
    expect(refusedBecause(lend({ method: 'getRelated', origin }))).toBe('this host did not say where the "getRelated" call is made, so it lends no module state');
  });

  it.each(misspelt)('is refused where an origin is accepted: %j', (origin) => {
    expect(() => inCallOrigin(origin, () => currentCallOrigin())).toThrow(/a call origin's kind is "run", "arrival" or "command"/);
  });

  it('a run origin without a run id is refused there too', () => {
    const nameless: CallOrigin = JSON.parse('{"kind":"run"}');
    expect(() => inCallOrigin(nameless, () => currentCallOrigin())).toThrow(/a run origin names its run/);
  });
});
