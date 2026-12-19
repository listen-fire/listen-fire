// The kit's Postgres store without a database: its statements are the files,
// word for word, and what each database error becomes. The runs against a real
// Postgres are in packages/embed/__test__/module_state_postgres.unit.test.ts.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { POSTGRES_STATEMENTS, postgresModuleState, STORE_BUSY } from '../state_postgres';
import type { PostgresConnection } from '../state_postgres';
import { CALL_ENDED, notEnded, STATE_LIMITS, StateRefusal } from '../module_state';

const file = (name: string): string => readFileSync(join(__dirname, '..', 'state_postgres', `${name}.sql`), 'utf8').replace(/\n$/, '');
const at = { tenant: 't', stateId: 's', module: '@lf/keeper' };

const aWrite = { key: 'k', value: '1', only: undefined, limits: STATE_LIMITS, ended: notEnded };

/** Lends connections whose `query` is `query`, and records each statement and each release. */
function lending(query: (text: string, params: unknown[]) => Promise<{ rows: unknown[] }>) {
  const asked: Array<{ text: string; params: unknown[] }> = [];
  const released: Array<Error | undefined> = [];
  const connect = async (): Promise<PostgresConnection> => ({
    query: (text, params) => {
      asked.push({ text, params });
      return query(text, params);
    },
    release: (error) => {
      released.push(error);
    },
  });
  return { connect, asked, released };
}

/** Connections that answer the setup check ready and each statement as `answer` says. */
function fakeConnect(answer: (text: string, params: unknown[]) => unknown[] | Error) {
  return lending(async (text, params) => {
    if (text.startsWith('select to_regclass')) return { rows: [{ ready: true }] };
    const rows = answer(text, params);
    if (rows instanceof Error) throw rows;
    return { rows };
  });
}

const kindOf = (text: string): string => (text.startsWith('select to_regclass') ? 'ready' : text.startsWith('do $setup$') ? 'setup' : text.startsWith('call') ? 'write' : 'get');

const coded = (code: string | undefined, message = 'from the database'): Error => Object.assign(new Error(message), code === undefined ? {} : { code });

describe('the statements', () => {
  it.each(Object.keys(POSTGRES_STATEMENTS))('%s is its file word for word', (name) => {
    expect(Reflect.get(POSTGRES_STATEMENTS, name)).toBe(file(name));
  });

  it('fill in the schema, and nothing else', async () => {
    const { connect, asked } = fakeConnect(() => [{ answer: 'written' }]);
    await postgresModuleState({ connect, schema: 'tenant_state' }).write(at, aWrite);
    expect(asked.map((one) => one.text)).toEqual([POSTGRES_STATEMENTS.ready.replaceAll('{schema}', '"tenant_state"'), POSTGRES_STATEMENTS.write.replaceAll('{schema}', '"tenant_state"')]);
    expect(asked[1].params).toEqual(['t', 's', '@lf/keeper', 'k', '1', false, null, 10_000, 16_777_216, 67_108_864, 268_435_456]);
  });
});

describe('the schema', () => {
  const nothing = lending(async () => ({ rows: [] })).connect;

  it.each(['', 'Upper', '1st', 'a-b', 'a b', 'a;drop', 'x'.repeat(64), '"quoted"', 'pg_state', 'pg_catalog', 'information_schema'])('refuses %j before any statement', (schema) => {
    expect(() => postgresModuleState({ connect: nothing, schema })).toThrow('a module state schema is lower case letters');
  });

  it('takes lower case letters, digits and underscores', () => {
    for (const schema of ['lf_module_state', '_x', 'a1', 'x'.repeat(63), 'information_schema_2', 'xpg_']) expect(() => postgresModuleState({ connect: nothing, schema })).not.toThrow();
  });

  it.each(['user', 'select', 'order', 'table'])('quotes %s, a word Postgres reserves, in every statement', async (schema) => {
    const { connect, asked } = fakeConnect(() => [{ value: '1' }]);
    await postgresModuleState({ connect, schema }).get(at, 'k');
    expect(asked.map((one) => one.text)).toEqual([POSTGRES_STATEMENTS.ready.replaceAll('{schema}', `"${schema}"`), POSTGRES_STATEMENTS.get.replaceAll('{schema}', `"${schema}"`)]);
    expect(asked[1].text).toContain(`from "${schema}".module_state`);
  });
});

describe('setup', () => {
  it('runs once per store, when the check finds something of this release missing, and tries again after a failure', async () => {
    let ready = false;
    let failures = 1;
    const { connect, asked, released } = lending(async (text) => {
      if (text.startsWith('select to_regclass')) return { rows: [{ ready }] };
      if (text.startsWith('do $setup$')) {
        if (failures-- > 0) throw coded('42P07', 'relation "module_state" already exists');
        ready = true;
      }
      return { rows: [] };
    });
    const store = postgresModuleState({ connect });
    await store.get(at, 'k');
    await store.get(at, 'k');
    expect(asked.map((one) => kindOf(one.text))).toEqual(['ready', 'setup', 'ready', 'setup', 'ready', 'get', 'get']);
    expect(released).toEqual([undefined, undefined, undefined]);
  });

  it('gives up after three tries, and the next call starts again', async () => {
    let setups = 0;
    const store = postgresModuleState(
      lending(async (text) => {
        if (text.startsWith('select to_regclass')) return { rows: [{ ready: false }] };
        setups += 1;
        throw coded(undefined, 'module state needs a database whose encoding is UTF8');
      }),
    );
    await expect(store.get(at, 'k')).rejects.toThrow('UTF8');
    expect(setups).toBe(3);
    await expect(store.get(at, 'k')).rejects.toThrow('UTF8');
    expect(setups).toBe(6);
  });

  it('counts a setup that succeeds but never reads ready, and stops after three with a fixed text', async () => {
    const { connect, asked } = lending(async (text) => ({ rows: text.startsWith('select to_regclass') ? [{ ready: false }] : [] }));
    await expect(postgresModuleState({ connect, schema: 'stuck' }).get(at, 'k')).rejects.toThrow("module state's setup ran 3 times in the schema stuck, and its tables and routines still do not read ready");
    expect(asked.map((one) => kindOf(one.text))).toEqual(['ready', 'setup', 'ready', 'setup', 'ready', 'setup', 'ready']);
  });

  it.each([[true], ['t'], ['true']])('reads ready answered as %j, as Postgres drivers answer a boolean', async (ready) => {
    const { connect, asked } = lending(async (text) => ({ rows: text.startsWith('select to_regclass') ? [{ ready }] : [] }));
    await postgresModuleState({ connect }).get(at, 'k');
    expect(asked.map((one) => kindOf(one.text))).toEqual(['ready', 'get']);
  });

  it.each(['55P03', '57014'])('answers a setup that gave up waiting (%s) busy, at once, and tries setup again at the next call', async (code) => {
    let setups = 0;
    let busy = true;
    let made = false;
    const store = postgresModuleState(
      lending(async (text) => {
        if (text.startsWith('select to_regclass')) return { rows: [{ ready: made }] };
        if (text.startsWith('do $setup$')) {
          setups += 1;
          if (busy) throw coded(code);
          made = true;
        }
        return { rows: [] };
      }),
    );
    await expect(store.get(at, 'k')).rejects.toEqual(new StateRefusal(STORE_BUSY));
    expect(setups).toBe(1);
    busy = false;
    await store.get(at, 'k');
    expect(setups).toBe(2);
  });

  it('fails at once on a table of its name with other columns, with the text setup raises', async () => {
    let setups = 0;
    const message = 'module state cannot use the table "s".module_state: it lacks the columns module state keeps; drop it, or give postgresModuleState another schema';
    const store = postgresModuleState({
      schema: 's',
      ...lending(async (text) => {
        if (text.startsWith('select to_regclass')) return { rows: [{ ready: false }] };
        setups += 1;
        throw coded('LFS01', message);
      }),
    });
    await expect(store.get(at, 'k')).rejects.toThrow(message);
    expect(setups).toBe(1);
  });

  it.each(['42P01', '3F000', '42883'])('forgets that setup was done when a call finds its tables or routines gone (%s), so the next call sets up again', async (code) => {
    let gone = false;
    const { connect, asked } = lending(async (text) => {
      if (text.startsWith('select to_regclass')) return { rows: [{ ready: !gone }] };
      if (text.startsWith('do $setup$')) gone = false;
      else if (gone) throw coded(code);
      return { rows: [] };
    });
    const store = postgresModuleState({ connect });
    await store.get(at, 'k');
    gone = true;
    await expect(store.get(at, 'k')).rejects.toMatchObject({ code });
    await store.get(at, 'k');
    expect(asked.map((one) => kindOf(one.text))).toEqual(['ready', 'get', 'get', 'ready', 'setup', 'ready', 'get']);
  });
});

describe('a write whose call has ended', () => {
  it('is not sent when the call ended while it waited for a connection, and the connection goes back', async () => {
    const { connect: lend, asked, released } = fakeConnect(() => [{ answer: 'written' }]);
    let over = false;
    let give: () => void = () => undefined;
    const queue = new Promise<void>((resolve) => {
      give = resolve;
    });
    let lends = 0;
    // The first connection (setup's) is lent at once; the write's waits in the pool's queue.
    const connect = async () => {
      lends += 1;
      if (lends > 1) await queue;
      return lend();
    };
    const store = postgresModuleState({ connect });
    const writing = store.write(at, { ...aWrite, ended: () => over });
    await new Promise((resolve) => setImmediate(resolve));
    over = true;
    give();
    await expect(writing).rejects.toEqual(new StateRefusal(CALL_ENDED));
    expect(asked.map((one) => kindOf(one.text))).toEqual(['ready']);
    expect(released).toEqual([undefined, undefined]);
  });

  it('is not sent when the call ended while setup ran, nor is either delete', async () => {
    let over = false;
    const { connect, asked } = lending(async (text) => {
      if (text.startsWith('select to_regclass')) {
        over = true;
        return { rows: [{ ready: true }] };
      }
      return { rows: [{ answer: 'written', deleted_keys: '0', deleted_states: '0' }] };
    });
    const ended = () => over;
    const store = postgresModuleState({ connect });
    await expect(store.write(at, { ...aWrite, ended })).rejects.toEqual(new StateRefusal(CALL_ENDED));
    await expect(store.deleteState({ tenant: 't', stateId: 's', ended })).rejects.toEqual(new StateRefusal(CALL_ENDED));
    await expect(store.deleteModule({ tenant: 't', module: '@lf/keeper', ended })).rejects.toEqual(new StateRefusal(CALL_ENDED));
    expect(asked.map((one) => kindOf(one.text))).toEqual(['ready']);
  });

  it('is asked right before the statement is sent, after setup and the connection', async () => {
    const order: string[] = [];
    const { connect: lend } = fakeConnect(() => {
      order.push('sent');
      return [{ answer: 'written' }];
    });
    const connect = async () => {
      order.push('lent');
      return lend();
    };
    const ended = () => {
      order.push('asked');
      return false;
    };
    await postgresModuleState({ connect }).write(at, { ...aWrite, ended });
    expect(order).toEqual(['lent', 'lent', 'asked', 'sent']);
  });
});

describe('whether calls are bounded', () => {
  it.each([
    [true, true],
    ['t', true],
    [false, false],
    ['f', false],
  ])('reads %j as %j', async (bounded, answer) => {
    const store = postgresModuleState(fakeConnect(() => [{ bounded }]));
    expect(await store.boundsCalls?.()).toBe(answer);
  });
});

describe('what each database error becomes', () => {
  it.each([
    ['55P03', 'a lock held past the lock timeout'],
    ['57014', 'a statement timeout'],
    ['40001', 'a serialisation failure'],
    ['40P01', 'a deadlock'],
  ])('%s (%s) is a refusal with a fixed text: nothing was changed', async (code) => {
    const { connect, released } = fakeConnect(() => coded(code));
    const store = postgresModuleState({ connect });
    const thrown = await store.write(at, aWrite).catch((error: unknown) => error);
    // Postgres rolled the statement back, and the connection is fit to lend again.
    expect(released.at(-1)).toBeUndefined();
    expect(thrown).toBeInstanceOf(StateRefusal);
    expect(thrown).toEqual(new StateRefusal(STORE_BUSY));
  });

  it('2D000 (called inside a transaction the caller opened) is a store failure that says so', async () => {
    const store = postgresModuleState(fakeConnect(() => coded('2D000', 'invalid transaction termination')));
    const thrown = await store.deleteState({ tenant: 't', stateId: 's', ended: notEnded }).catch((error: unknown) => error);
    expect(thrown).not.toBeInstanceOf(StateRefusal);
    expect(String(thrown)).toContain('inside a transaction the caller opened');
  });

  it.each([
    [undefined, 'Connection terminated unexpectedly'],
    ['57P01', 'terminating connection due to administrator command'],
    ['08006', 'connection failure'],
    ['23505', 'duplicate key'],
  ])('%s (%s) is the error itself, which the host logs and tells the module as a store failure', async (code, message) => {
    const { connect, released } = fakeConnect(() => coded(code, message));
    const store = postgresModuleState({ connect });
    const thrown = await store.get(at, 'k').catch((error: unknown) => error);
    expect(thrown).not.toBeInstanceOf(StateRefusal);
    expect(String(thrown)).toContain(message);
    expect(released.at(-1)).toBe(thrown);
  });

  it('a thrown value that is not an Error drops its connection as an Error does', async () => {
    const { connect, released } = lending(async (text) => {
      if (text.startsWith('select to_regclass')) return { rows: [{ ready: true }] };
      throw 'connection reset';
    });
    const thrown = await postgresModuleState({ connect }).get(at, 'k').catch((error: unknown) => error);
    expect(thrown).toBe('connection reset');
    expect(released.at(-1)).toEqual(new Error('a non-Error was thrown: connection reset'));
  });

  it('LFC01 is the refusal of a text that is not a cursor, in the words listen-fire uses', async () => {
    const store = postgresModuleState(fakeConnect(() => coded('LFC01')));
    await expect(store.entries(at, '', '0x10')).rejects.toEqual(new StateRefusal('"0x10" is not a cursor this module state gave'));
  });
});

describe('the answers', () => {
  it('reads a page and its next cursor from the marker row', async () => {
    const store = postgresModuleState(
      fakeConnect(() => [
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
    const store = postgresModuleState(fakeConnect(() => [row]));
    expect(await store.write(at, aWrite)).toEqual(answer);
  });

  it('refuses a row it cannot read as a store failure', async () => {
    const store = postgresModuleState(fakeConnect(() => [{ answer: 'maybe' }]));
    await expect(store.write(at, aWrite)).rejects.toThrow('the module state store answered a write with "maybe"');
  });
});
