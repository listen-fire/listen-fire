// The kit's Postgres store without a database: its statements are the files,
// word for word, and what each database error becomes. The runs against a real
// Postgres are in packages/embed/__test__/module_state_postgres.unit.test.ts.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { POSTGRES_STATEMENTS, postgresModuleState, STORE_BUSY } from '../state_postgres';
import { STATE_LIMITS, StateRefusal } from '../module_state';

const file = (name: string): string => readFileSync(join(__dirname, '..', 'state_postgres', `${name}.sql`), 'utf8').replace(/\n$/, '');
const at = { tenant: 't', stateId: 's', module: '@lf/keeper' };

/** A query function that answers the setup check ready and each statement as `answer` says. */
function fakeQuery(answer: (text: string, params: unknown[]) => unknown[] | Error) {
  const asked: Array<{ text: string; params: unknown[] }> = [];
  const query = async (text: string, params: unknown[]) => {
    asked.push({ text, params });
    if (text.startsWith('select to_regclass')) return { rows: [{ ready: true }] };
    const rows = answer(text, params);
    if (rows instanceof Error) throw rows;
    return { rows };
  };
  return { query, asked };
}

const coded = (code: string | undefined, message = 'from the database'): Error => Object.assign(new Error(message), code === undefined ? {} : { code });

describe('the statements', () => {
  it.each(Object.keys(POSTGRES_STATEMENTS))('%s is its file word for word', (name) => {
    expect(Reflect.get(POSTGRES_STATEMENTS, name)).toBe(file(name));
  });

  it('fill in the schema, and nothing else', async () => {
    const { query, asked } = fakeQuery(() => [{ answer: 'written' }]);
    await postgresModuleState({ query, schema: 'tenant_state' }).write(at, { key: 'k', value: '1', only: undefined, limits: STATE_LIMITS });
    expect(asked.map((one) => one.text)).toEqual([POSTGRES_STATEMENTS.ready.replaceAll('{schema}', 'tenant_state'), POSTGRES_STATEMENTS.write.replaceAll('{schema}', 'tenant_state')]);
    expect(asked[1].params).toEqual(['t', 's', '@lf/keeper', 'k', '1', false, null, 10_000, 16_777_216, 67_108_864, 268_435_456]);
  });
});

describe('the schema', () => {
  it.each(['', 'Upper', '1st', 'a-b', 'a b', 'a;drop', 'x'.repeat(64), '"quoted"'])('refuses %j before any statement', (schema) => {
    expect(() => postgresModuleState({ query: async () => ({ rows: [] }), schema })).toThrow('a module state schema is lower case letters');
  });

  it('takes lower case letters, digits and underscores', () => {
    for (const schema of ['lf_module_state', '_x', 'a1', 'x'.repeat(63)]) expect(() => postgresModuleState({ query: async () => ({ rows: [] }), schema })).not.toThrow();
  });
});

describe('setup', () => {
  it('runs once per store, when the check finds something of this release missing, and tries again after a failure', async () => {
    const asked: string[] = [];
    let ready = false;
    let failures = 1;
    const store = postgresModuleState({
      query: async (text) => {
        asked.push(text.startsWith('select to_regclass') ? 'ready' : text.startsWith('do $setup$') ? 'setup' : 'get');
        if (text.startsWith('select to_regclass')) return { rows: [{ ready }] };
        if (text.startsWith('do $setup$')) {
          if (failures-- > 0) throw coded('42P07', 'relation "module_state" already exists');
          ready = true;
        }
        return { rows: [] };
      },
    });
    await store.get(at, 'k');
    await store.get(at, 'k');
    expect(asked).toEqual(['ready', 'setup', 'ready', 'setup', 'ready', 'get', 'get']);
  });

  it('gives up after three tries, and the next call starts again', async () => {
    let setups = 0;
    const store = postgresModuleState({
      query: async (text) => {
        if (text.startsWith('select to_regclass')) return { rows: [{ ready: false }] };
        setups += 1;
        throw coded(undefined, 'module state needs a database whose encoding is UTF8');
      },
    });
    await expect(store.get(at, 'k')).rejects.toThrow('UTF8');
    expect(setups).toBe(3);
    await expect(store.get(at, 'k')).rejects.toThrow('UTF8');
    expect(setups).toBe(6);
  });
});

describe('what each database error becomes', () => {
  it.each([
    ['55P03', 'a lock held past the lock timeout'],
    ['57014', 'a statement timeout'],
    ['40001', 'a serialisation failure'],
    ['40P01', 'a deadlock'],
  ])('%s (%s) is a refusal with a fixed text: nothing was changed', async (code) => {
    const store = postgresModuleState(fakeQuery(() => coded(code)));
    const thrown = await store.write(at, { key: 'k', value: '1', only: undefined, limits: STATE_LIMITS }).catch((error: unknown) => error);
    expect(thrown).toBeInstanceOf(StateRefusal);
    expect(thrown).toEqual(new StateRefusal(STORE_BUSY));
  });

  it('2D000 (called inside a transaction the caller opened) is a store failure that says so', async () => {
    const store = postgresModuleState(fakeQuery(() => coded('2D000', 'invalid transaction termination')));
    const thrown = await store.deleteState({ tenant: 't', stateId: 's' }).catch((error: unknown) => error);
    expect(thrown).not.toBeInstanceOf(StateRefusal);
    expect(String(thrown)).toContain('inside a transaction the caller opened');
  });

  it.each([
    [undefined, 'Connection terminated unexpectedly'],
    ['57P01', 'terminating connection due to administrator command'],
    ['08006', 'connection failure'],
    ['23505', 'duplicate key'],
  ])('%s (%s) is the error itself, which the host logs and tells the module as a store failure', async (code, message) => {
    const store = postgresModuleState(fakeQuery(() => coded(code, message)));
    const thrown = await store.get(at, 'k').catch((error: unknown) => error);
    expect(thrown).not.toBeInstanceOf(StateRefusal);
    expect(String(thrown)).toContain(message);
  });

  it('LFC01 is the refusal of a text that is not a cursor, in the words listen-fire uses', async () => {
    const store = postgresModuleState(fakeQuery(() => coded('LFC01')));
    await expect(store.entries(at, '', '0x10')).rejects.toEqual(new StateRefusal('"0x10" is not a cursor this module state gave'));
  });
});

describe('the answers', () => {
  it('reads a page and its next cursor from the marker row', async () => {
    const store = postgresModuleState(
      fakeQuery(() => [
        { entry_key: 'a', entry_value: '1', next_cursor: null },
        { entry_key: 'b', entry_value: '"two"', next_cursor: null },
        { entry_key: null, entry_value: null, next_cursor: '7' },
      ]),
    );
    expect(await store.entries(at, '', undefined)).toEqual({ entries: [{ key: 'a', value: '1' }, { key: 'b', value: '"two"' }], next: '7' });
  });

  it.each([
    [{ answer: 'written' }, { kind: 'written' }],
    [{ answer: 'changed', held: '{ "a": 1 }' }, { kind: 'changed', current: '{ "a": 1 }' }],
    [{ answer: 'changed', held: null }, { kind: 'changed', current: undefined }],
    [{ answer: 'state', would_keys: '4', would_bytes: '9' }, { kind: 'refused', limit: 'state', keys: 4, bytes: 9 }],
    [{ answer: 'module', would_bytes: 17n }, { kind: 'refused', limit: 'module', bytes: 17 }],
    [{ answer: 'tenant', would_bytes: 18 }, { kind: 'refused', limit: 'tenant', bytes: 18 }],
  ])('reads write row %# as its answer', async (row, answer) => {
    const store = postgresModuleState(fakeQuery(() => [row]));
    expect(await store.write(at, { key: 'k', value: '1', only: undefined, limits: STATE_LIMITS })).toEqual(answer);
  });

  it('refuses a row it cannot read as a store failure', async () => {
    const store = postgresModuleState(fakeQuery(() => [{ answer: 'maybe' }]));
    await expect(store.write(at, { key: 'k', value: '1', only: undefined, limits: STATE_LIMITS })).rejects.toThrow('the module state store answered a write with "maybe"');
  });
});
