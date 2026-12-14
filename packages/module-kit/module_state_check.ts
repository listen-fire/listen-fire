// What an embedder runs against their own ModuleStateStore before trusting it:
// the answers both of the kit's stores give, and the cases two processes over
// one database get wrong when a write is not one step. It counts nothing
// itself: what a store counts is read through a probe, a write of a fresh key
// with no room, whose refusal says what the state would hold.

import { randomUUID } from 'node:crypto';

import { CALL_ENDED, notACursor, notEnded, PAGE_BYTES, STATE_LIMITS, StateRefusal, utf8Bytes } from './module_state';
import type { ModuleStateStore, StateAt, StateLimits, StateWrite } from './module_state';

export interface StoreCheckOptions {
  /** A store over your database. It is called twice, and each store must hold
   *  connections of its own: the two stand in for two processes, and a lock
   *  the two shared inside one process would pass here and fail in production. */
  open: () => ModuleStateStore | Promise<ModuleStateStore>;
  /** How many rounds each case of two stores at once runs. Default 50. */
  rounds?: number;
}

const NO_ROOM: StateLimits = { stateKeys: 0, stateBytes: 0, moduleBytes: 0, tenantBytes: 0 };
const PROBE_KEY = '\u{1F50E} lf probe';
const PROBE_BYTES = utf8Bytes(PROBE_KEY) + 1;
const MODULE = '@lf-check/one';
const OTHER_MODULE = '@lf-check/two';

const limited = (change: Partial<StateLimits>): StateLimits => ({ ...STATE_LIMITS, ...change });
const set = (key: string, value: string, limits: StateLimits = STATE_LIMITS): StateWrite => ({ key, value, only: undefined, limits, ended: notEnded });
const removal = (key: string): StateWrite => ({ key, value: undefined, only: undefined, limits: STATE_LIMITS, ended: notEnded });
const ifHolds = (write: StateWrite, expected: string | undefined): StateWrite => ({ ...write, only: { expected } });

/** What the check answers: what the store got wrong (empty when nothing), and
 *  the properties it could not check, because the store does not say. A store
 *  with nothing found and something not checked has passed only the rest. */
export interface StoreCheckResult {
  found: string[];
  notChecked: string[];
}

/** What the check reports for a store whose database lets a call run for ever. */
export const UNBOUNDED_CALLS = "the store's connections have statement_timeout 0: set a statement_timeout on them, or a slow call holds one of the process's four turns for as long as the database takes";
const NOT_CHECKED_BOUNDS = "every call is bounded by the database: the store has no boundsCalls(), so whether its database ends a call that runs too long was not checked; set a statement_timeout on its connections";
const text = (value: unknown): string => JSON.stringify(value) ?? 'undefined';

/** Every entry of a state, page by page. */
async function listing(store: ModuleStateStore, at: StateAt, prefix = ''): Promise<Array<{ key: string; value: string }>> {
  const found: Array<{ key: string; value: string }> = [];
  for (let after: string | undefined, pages = 0; pages < 10_000; pages += 1) {
    const page = await store.entries(at, prefix, after);
    found.push(...page.entries.map(({ key, value }) => ({ key, value })));
    if (page.next === undefined) return found;
    after = page.next;
  }
  throw new Error('a listing did not end in 10000 pages');
}

const usageOf = (found: Array<{ key: string; value: string }>) => ({ keys: found.length, bytes: found.reduce((sum, entry) => sum + utf8Bytes(entry.key) + utf8Bytes(entry.value), 0) });

/** What the store counts for a state. */
async function counted(store: ModuleStateStore, at: StateAt): Promise<{ keys: number; bytes: number }> {
  const answer = await store.write(at, set(PROBE_KEY, '0', NO_ROOM));
  if (answer.kind !== 'refused' || answer.limit !== 'state') throw new Error(`a write with no room was answered ${text(answer)}`);
  return { keys: answer.keys - 1, bytes: answer.bytes - PROBE_BYTES };
}

/** A check's findings: each case adds what it saw differ. */
class Findings {
  readonly found: string[] = [];
  readonly notChecked: string[] = [];
  case = '';

  same(what: string, actual: unknown, expected: unknown): void {
    if (text(actual) !== text(expected)) this.found.push(`${this.case}: ${what} was ${text(actual)}, expected ${text(expected)}`);
  }

  /** What the state counts equals what a listing holds. */
  async countsHold(store: ModuleStateStore, at: StateAt, when: string): Promise<void> {
    this.same(`${when}, what the store counts against what it lists`, await counted(store, at), usageOf(await listing(store, at)));
  }
}

interface Places {
  tenant: string;
  otherTenant: string;
  at: (stateId: string, module?: string, tenant?: string) => StateAt;
}

type Case = (stores: { one: ModuleStateStore; two: ModuleStateStore; places: Places; rounds: number }, findings: Findings) => Promise<void>;

const CASES: Record<string, Case> = {
  async 'text comes back as it was written'({ one, places }, findings) {
    const at = places.at('text');
    const values = ['{ "b":1, "a":2 }', '"\\u00e9\\n\\"\\\\"', '"é 😀 ü"', '[1.0, -0, 1e2]', `"${'x'.repeat(262_142)}"`];
    for (const [index, value] of values.entries()) await one.write(at, set(`v${index}`, value));
    const longKey = 'k'.repeat(512);
    await one.write(at, set(longKey, '1'));
    for (const [index, value] of values.entries()) findings.same(`get of v${index}`, await one.get(at, `v${index}`), value);
    findings.same('get of a 512 byte key', await one.get(at, longKey), '1');
    findings.same('the listing', await listing(one, at), [...values.map((value, index) => ({ key: `v${index}`, value })), { key: longKey, value: '1' }]);
  },

  async 'keys that differ by a trailing space, letter case or composition stay apart'({ one, places }, findings) {
    const at = places.at('apart');
    const keys = ['a', 'a ', 'A', 'é', 'é'];
    for (const [index, key] of keys.entries()) await one.write(at, set(key, String(index)));
    for (const [index, key] of keys.entries()) findings.same(`get of ${text(key)}`, await one.get(at, key), String(index));
    findings.same('the keys listed', (await listing(one, at)).map((entry) => entry.key), keys);
  },

  async 'a state is held to its keys and its bytes, met at the limit and refused one past'({ one, places }, findings) {
    const at = places.at('state');
    for (const key of ['a', 'b', 'c']) findings.same(`the write of ${key} under 3 keys`, await one.write(at, set(key, '1', limited({ stateKeys: 3 }))), { kind: 'written' });
    findings.same('the fourth key under 3 keys', await one.write(at, set('d', '1', limited({ stateKeys: 3 }))), { kind: 'refused', limit: 'state', keys: 4, bytes: 8 });
    findings.same('a replacement at exactly 6 bytes under 6', await one.write(at, set('a', '1', limited({ stateBytes: 6 }))), { kind: 'written' });
    findings.same('a write to 7 bytes under 6', await one.write(at, set('a', '12', limited({ stateBytes: 6 }))), { kind: 'refused', limit: 'state', keys: 3, bytes: 7 });
  },

  async 'sizes are UTF-8 bytes, at the limit and one past'({ one, places }, findings) {
    const at = places.at('bytes');
    // 'é' is 2 bytes and '"😀"' is 6, though JavaScript counts them 1 and 4 long.
    findings.same('8 bytes under 8', await one.write(at, set('é', '"😀"', limited({ stateBytes: 8 }))), { kind: 'written' });
    findings.same('8 more bytes under 15', await one.write(at, set('ü', '"😀"', limited({ stateBytes: 15 }))), { kind: 'refused', limit: 'state', keys: 2, bytes: 16 });
    findings.same('8 more bytes under 16', await one.write(at, set('ü', '"😀"', limited({ stateBytes: 16 }))), { kind: 'written' });
  },

  async "a module's bytes are summed across its states, a tenant's across its modules, in that tenant only"({ one, places }, findings) {
    const [a, b, other] = [places.at('sum-a'), places.at('sum-b'), places.at('sum-a', OTHER_MODULE)];
    await one.write(a, set('k', '"12345"'));
    findings.same('a second state past the module', await one.write(b, set('k', '"12345"', limited({ moduleBytes: 15 }))), { kind: 'refused', limit: 'module', bytes: 16 });
    findings.same('a second state at the module', await one.write(b, set('k', '"12345"', limited({ moduleBytes: 16 }))), { kind: 'written' });
    findings.same('another module past the tenant', await one.write(other, set('k', '"12345"', limited({ tenantBytes: 23 }))), { kind: 'refused', limit: 'tenant', bytes: 24 });
    findings.same('another module, not held to the first module', await one.write(other, set('k', '"12345"', limited({ moduleBytes: 8, tenantBytes: 24 }))), { kind: 'written' });
    const elsewhere = places.at('sum-a', MODULE, places.otherTenant);
    findings.same('the same module in another tenant', await one.write(elsewhere, set('k', '"12345"', limited({ moduleBytes: 8, tenantBytes: 8 }))), { kind: 'written' });
  },

  async 'the narrowest limit a write passes is the one named, as Rust checks them'({ one, places }, findings) {
    const at = places.at('narrow');
    await one.write(at, set('k', '"12345"'));
    findings.same('past the state and the totals', await one.write(at, set('j', '"12345"', limited({ stateKeys: 1, moduleBytes: 10, tenantBytes: 10 }))), { kind: 'refused', limit: 'state', keys: 2, bytes: 16 });
    findings.same('past the module and the tenant', await one.write(places.at('narrow-2'), set('j', '"12345"', limited({ moduleBytes: 10, tenantBytes: 10 }))), { kind: 'refused', limit: 'module', bytes: 16 });
  },

  async 'a state already past its limit refuses a shrinking replacement; only the totals let a shrink through'({ one, places }, findings) {
    const at = places.at('shrink');
    for (const key of ['a', 'b', 'c']) await one.write(at, set(key, '"a longer value"'));
    findings.same('a shrink past 2 keys', await one.write(at, set('a', '1', limited({ stateKeys: 2 }))), { kind: 'refused', limit: 'state', keys: 3, bytes: 36 });
    findings.same('a shrink past the module and tenant totals', await one.write(at, set('a', '1', limited({ moduleBytes: 0, tenantBytes: 0 }))), { kind: 'written' });
    findings.same('a removal past 2 keys', await one.write(at, { ...removal('b'), limits: limited({ stateKeys: 2 }) }), { kind: 'written' });
  },

  async 'a conditional write is held to every limit a plain write is'({ one, places }, findings) {
    const at = places.at('only-limits');
    await one.write(at, set('k', '"12345"'));
    findings.same('a new key past the state keys', await one.write(at, ifHolds(set('j', '1', limited({ stateKeys: 1 })), undefined)), { kind: 'refused', limit: 'state', keys: 2, bytes: 10 });
    findings.same('a replacement past the state bytes', await one.write(at, ifHolds(set('k', '"123456"', limited({ stateBytes: 8 })), '"12345"')), { kind: 'refused', limit: 'state', keys: 1, bytes: 9 });
    findings.same('a new key past the module', await one.write(at, ifHolds(set('j', '1', limited({ moduleBytes: 9 })), undefined)), { kind: 'refused', limit: 'module', bytes: 10 });
    findings.same('a new key past the tenant', await one.write(at, ifHolds(set('j', '1', limited({ tenantBytes: 9 })), undefined)), { kind: 'refused', limit: 'tenant', bytes: 10 });
    findings.same('what is held after them', [await one.get(at, 'k'), await one.get(at, 'j')], ['"12345"', undefined]);
    await findings.countsHold(one, at, 'after the refused conditional writes');
  },

  async 'a replacement that grows is held to the module and tenant totals'({ one, places }, findings) {
    const at = places.at('grow');
    await one.write(at, set('k', '1'));
    findings.same('a replacement past the module', await one.write(at, set('k', '"12345"', limited({ moduleBytes: 7 }))), { kind: 'refused', limit: 'module', bytes: 8 });
    findings.same('a replacement past the tenant', await one.write(at, set('k', '"12345"', limited({ tenantBytes: 7 }))), { kind: 'refused', limit: 'tenant', bytes: 8 });
    findings.same('k after them', await one.get(at, 'k'), '1');
    findings.same('a replacement at both', await one.write(at, set('k', '"12345"', limited({ moduleBytes: 8, tenantBytes: 8 }))), { kind: 'written' });
  },

  async "a state's own bytes count toward the totals it is written under"({ one, places }, findings) {
    const at = places.at('own');
    await one.write(at, set('a', '"12345"'));
    findings.same('a second key past the module', await one.write(at, set('b', '"12345"', limited({ moduleBytes: 15 }))), { kind: 'refused', limit: 'module', bytes: 16 });
    findings.same('a second key past the tenant', await one.write(at, set('b', '"12345"', limited({ tenantBytes: 15 }))), { kind: 'refused', limit: 'tenant', bytes: 16 });
    findings.same('a second key at both', await one.write(at, set('b', '"12345"', limited({ moduleBytes: 16, tenantBytes: 16 }))), { kind: 'written' });
  },

  async 'a write or delete whose call has ended is not made'({ one, places }, findings) {
    const at = places.at('ended');
    await one.write(at, set('k', '1'));
    const ended = () => true;
    const refusal = (work: () => Promise<unknown>) =>
      work().then(
        (answer) => `answered ${text(answer)}`,
        (error: unknown) => (error instanceof StateRefusal ? error.message : `threw ${String(error)}`),
      );
    findings.same('a replacement', await refusal(() => one.write(at, { ...set('k', '2'), ended })), CALL_ENDED);
    findings.same('a new key', await refusal(() => one.write(at, { ...set('j', '2'), ended })), CALL_ENDED);
    findings.same('a removal', await refusal(() => one.write(at, { ...removal('k'), ended })), CALL_ENDED);
    findings.same('a conditional write', await refusal(() => one.write(at, { ...ifHolds(set('k', '3'), '1'), ended })), CALL_ENDED);
    findings.same('deleteState', await refusal(() => one.deleteState({ tenant: places.tenant, stateId: 'ended', ended })), CALL_ENDED);
    findings.same('deleteModule', await refusal(() => one.deleteModule({ tenant: places.tenant, module: MODULE, ended })), CALL_ENDED);
    findings.same('what is held after them', await listing(one, at), [{ key: 'k', value: '1' }]);
    await findings.countsHold(one, at, 'after them');
  },

  async 'every call is bounded by the database'({ one, two }, findings) {
    for (const store of [one, two]) {
      if (store.boundsCalls === undefined) {
        // Not a finding: a store may not know, but the embedder is told the property went unchecked.
        if (!findings.notChecked.includes(NOT_CHECKED_BOUNDS)) findings.notChecked.push(NOT_CHECKED_BOUNDS);
      } else if (!(await store.boundsCalls())) {
        findings.found.push(`${findings.case}: ${UNBOUNDED_CALLS}`);
        return;
      }
    }
  },

  async 'a refused write changes nothing'({ one, places }, findings) {
    const at = places.at('refused');
    await one.write(at, set('k', '"held"'));
    const before = { listing: await listing(one, at), counted: await counted(one, at), k: await one.get(at, 'k') };
    const refused: Array<[string, StateWrite]> = [
      ['a new key', set('new', '1', limited({ stateKeys: 1 }))],
      ['a replacement', set('k', '"longer than held"', limited({ stateBytes: 5 }))],
      ['a module total', set('new', '1', limited({ moduleBytes: 1 }))],
      ['a tenant total', set('new', '1', limited({ tenantBytes: 1 }))],
    ];
    for (const [what, write] of refused) {
      findings.same(`the kind of ${what}`, (await one.write(at, write)).kind, 'refused');
      findings.same(`after ${what}`, { listing: await listing(one, at), counted: await counted(one, at), k: await one.get(at, 'k') }, before);
    }
    findings.same('a new key refused, then read', await one.get(at, 'new'), undefined);
    await one.write(places.at('refused-first', OTHER_MODULE), set('new', '1', limited({ stateKeys: 0 })));
    findings.same('a refused first write of a state leaves no state to delete', await one.deleteModule({ tenant: places.tenant, module: OTHER_MODULE, ended: notEnded }), { keys: 0, states: 0 });
  },

  async 'a conditional write compares exact text'({ one, places }, findings) {
    const at = places.at('only');
    await one.write(at, set('k', '{ "a": 1 }'));
    findings.same('the same value spelled otherwise', await one.write(at, { ...set('k', '2'), only: { expected: '{"a":1}' } }), { kind: 'changed', current: '{ "a": 1 }' });
    findings.same('unset expected of a key that is there', await one.write(at, { ...set('k', '2'), only: { expected: undefined } }), { kind: 'changed', current: '{ "a": 1 }' });
    findings.same('unset expected of a key that is not', await one.write(at, { ...set('fresh', '2'), only: { expected: undefined } }), { kind: 'written' });
    findings.same('an expected text of a key that is not', await one.write(at, { ...set('absent', '2'), only: { expected: '1' } }), { kind: 'changed', current: undefined });
    findings.same('the exact text', await one.write(at, { ...set('k', '2'), only: { expected: '{ "a": 1 }' } }), { kind: 'written' });
    findings.same('a removal that does not match', await one.write(at, { ...removal('k'), only: { expected: '3' } }), { kind: 'changed', current: '2' });
    findings.same('k after it', await one.get(at, 'k'), '2');
    findings.same('a removal that matches', await one.write(at, { ...removal('k'), only: { expected: '2' } }), { kind: 'written' });
    findings.same('k after it', await one.get(at, 'k'), undefined);
    await findings.countsHold(one, at, 'after the conditional writes');
  },

  async 'a removal frees its key and bytes, and removing what is not there is written'({ one, places }, findings) {
    const at = places.at('removal');
    findings.same('a removal of a key never written', await one.write(at, removal('never')), { kind: 'written' });
    await one.write(at, set('k', '"abc"'));
    await one.write(at, set('j', '1'));
    findings.same('a removal', await one.write(at, removal('k')), { kind: 'written' });
    findings.same('what is counted after it', await counted(one, at), { keys: 1, bytes: 2 });
  },

  async 'a prefix is text, not a pattern'({ one, places }, findings) {
    const at = places.at('prefix');
    for (const key of ['a%b', 'a_b', 'aXb', 'a\\b', 'ab', 'é/1', 'e/1']) await one.write(at, set(key, '1'));
    for (const [prefix, keys] of [['a%', ['a%b']], ['a_', ['a_b']], ['a\\', ['a\\b']], ['é/', ['é/1']], ['', ['a%b', 'a_b', 'aXb', 'a\\b', 'ab', 'é/1', 'e/1']]] as const) {
      findings.same(`the keys under ${text(prefix)}`, (await listing(one, at, prefix)).map((entry) => entry.key), keys);
    }
  },

  async 'a cursor is what Rust reads as an i64, and anything else is refused as not one'({ one, places }, findings) {
    const at = places.at('cursor');
    await one.write(at, set('k', '1'));
    for (const after of ['5 ', ' 5', '1e3', '0x10', '1_000', '1.5', '', '+', '9223372036854775808', '-9223372036854775809']) {
      const thrown = await one.entries(at, '', after).then(
        () => undefined,
        (error: unknown) => error,
      );
      findings.same(`listing after ${text(after)}`, thrown instanceof StateRefusal ? thrown.message : `not refused: ${String(thrown)}`, notACursor(after));
    }
    for (const after of ['0', '+0', '-5', '-9223372036854775808']) findings.same(`entries after ${text(after)}`, (await one.entries(at, '', after)).entries.length, 1);
    findings.same('entries after 9223372036854775807', (await one.entries(at, '', '9223372036854775807')).entries.length, 0);
  },

  async 'a page holds at most 1048576 bytes unless its one entry is larger'({ one, places }, findings) {
    const at = places.at('pages');
    const big = `"${'x'.repeat(299_998)}"`;
    for (const key of ['1', '2', '3', '4', '5']) await one.write(at, set(key, big));
    const first = await one.entries(at, '', undefined);
    findings.same('the first page', first.entries.map((entry) => entry.key), ['1', '2', '3']);
    const second = first.next === undefined ? undefined : await one.entries(at, '', first.next);
    findings.same('the second page', second?.entries.map((entry) => entry.key), ['4', '5']);
    findings.same('the next of the last page', second?.next, undefined);
    const alone = places.at('pages-alone');
    await one.write(alone, set('big', `"${'x'.repeat(1_100_000)}"`, limited({})));
    await one.write(alone, set('small', '1'));
    const page = await one.entries(alone, '', undefined);
    findings.same('a page whose first entry is larger', page.entries.map((entry) => entry.key), ['big']);
    findings.same('the page after it', page.next === undefined ? undefined : (await one.entries(alone, '', page.next)).entries.map((entry) => entry.key), ['small']);
    findings.same('the page limit', PAGE_BYTES, 1_048_576);
  },

  async 'a listing by one store while the other removes keys neither skips nor repeats a key that stays'({ one, two, places }, findings) {
    const at = places.at('listing');
    const value = `"${'x'.repeat(261_998)}"`;
    const keys = Array.from({ length: 12 }, (_unused, index) => `k${index}`);
    for (const key of keys) await one.write(at, set(key, value));
    const first = await one.entries(at, '', undefined);
    const removed = first.entries.slice(0, 4).map((entry) => entry.key);
    for (const key of removed) await two.write(at, removal(key));
    // A rewritten key keeps its place.
    await two.write(at, set('k6', '"rewritten"'));
    const seen = first.entries.map((entry) => entry.key);
    for (let after = first.next; after !== undefined; ) {
      const page = await one.entries(at, '', after);
      seen.push(...page.entries.map((entry) => entry.key));
      after = page.next;
    }
    findings.same('the keys seen', seen, keys);
    findings.same('a listing afterwards', (await listing(one, at)).map((entry) => entry.key), keys.filter((key) => !removed.includes(key)));
  },

  async 'equal state ids and modules in two tenants stay apart'({ one, two, places }, findings) {
    const mine = places.at('same');
    const theirs = places.at('same', MODULE, places.otherTenant);
    await Promise.all([one.write(mine, set('k', '"mine"')), two.write(theirs, set('k', '"theirs"'))]);
    findings.same('get in each tenant', [await one.get(mine, 'k'), await one.get(theirs, 'k')], ['"mine"', '"theirs"']);
    findings.same('the listing in the other tenant', await listing(two, theirs), [{ key: 'k', value: '"theirs"' }]);
    findings.same('a conditional write in the other tenant', await two.write(theirs, { ...set('k', '1'), only: { expected: '"mine"' } }), { kind: 'changed', current: '"theirs"' });
    findings.same('a tenant at its total, then a write in the other', await two.write(theirs, set('j', '1', limited({ tenantBytes: 12 }))), { kind: 'written' });
    findings.same('a removal in one tenant', await one.write(mine, removal('k')), { kind: 'written' });
    findings.same('the other tenant after it', await one.get(theirs, 'k'), '"theirs"');
    await findings.countsHold(two, theirs, 'the other tenant after a removal in the first');
    await one.write(mine, set('k', '"mine"'));
    findings.same('deleteState in one tenant', await one.deleteState({ tenant: places.tenant, stateId: 'same', ended: notEnded }), { keys: 1 });
    findings.same('the other tenant after it', await one.get(theirs, 'k'), '"theirs"');
    await one.write(mine, set('k', '"mine again"'));
    findings.same('deleteModule in the other tenant', await two.deleteModule({ tenant: places.otherTenant, module: MODULE, ended: notEnded }), { keys: 2, states: 1 });
    findings.same('the first tenant after it', await one.get(mine, 'k'), '"mine again"');
  },

  async 'distinct first keys written at once from two stores pass a key limit not once'({ one, two, places, rounds }, findings) {
    for (let round = 0; round < Math.max(1, Math.ceil(rounds / 10)); round += 1) {
      const at = places.at(`race-keys-${round}`);
      const answers = await Promise.all(Array.from({ length: 10 }, (_unused, index) => (index % 2 === 0 ? one : two).write(at, set(`k${index}`, '1', limited({ stateKeys: 5 })))));
      findings.same(`round ${round}: the writes that landed`, answers.filter((answer) => answer.kind === 'written').length, 5);
      findings.same(`round ${round}: the keys held`, (await listing(one, at)).length, 5);
      await findings.countsHold(one, at, `round ${round}`);
    }
  },

  async 'two stores at once: first writes of one key, removals of one key, a write racing a delete of its state'({ one, two, places, rounds }, findings) {
    const at = places.at('race');
    const settle = async (work: Array<Promise<unknown>>) => (await Promise.allSettled(work)).flatMap((outcome) => (outcome.status === 'rejected' ? [String(outcome.reason)] : []));
    const failed: string[] = [];
    for (let round = 0; round < rounds; round += 1) {
      const key = `k${round}`;
      failed.push(...(await settle([one.write(at, set(key, '"first"')), two.write(at, set(key, '"second"'))])));
      await findings.countsHold(one, at, `round ${round}, two first writes`);
      failed.push(...(await settle([one.write(at, removal(key)), two.write(at, removal(key))])));
      await findings.countsHold(one, at, `round ${round}, two removals`);
      await one.write(at, set('kept', '1'));
      failed.push(...(await settle([one.write(at, set(`late${round}`, '"late"')), two.deleteState({ tenant: places.tenant, stateId: 'race', ended: notEnded })])));
      await findings.countsHold(one, at, `round ${round}, a write racing a delete`);
    }
    findings.same('the calls that threw', failed, []);
    await two.deleteModule({ tenant: places.tenant, module: MODULE, ended: notEnded });
    findings.same('what is left after deleteModule', await listing(one, at), []);
    await findings.countsHold(one, at, 'after deleteModule');
  },

  async 'deleteState takes the id from every module of the tenant; deleteModule takes the module from every id'({ one, places }, findings) {
    const writes: Array<[StateAt, string]> = [
      [places.at('d1'), 'a'],
      [places.at('d1'), 'b'],
      [places.at('d1', OTHER_MODULE), 'c'],
      [places.at('d2'), 'd'],
      [places.at('d1', MODULE, places.otherTenant), 'e'],
      [places.at('d2', OTHER_MODULE), 'f'],
    ];
    for (const [at, key] of writes) await one.write(at, set(key, '1'));
    findings.same('deleteState of d1', await one.deleteState({ tenant: places.tenant, stateId: 'd1', ended: notEnded }), { keys: 3 });
    findings.same('d1 after it, in both modules', [await listing(one, places.at('d1')), await listing(one, places.at('d1', OTHER_MODULE))], [[], []]);
    findings.same('d2 and the other tenant after it', [(await listing(one, places.at('d2'))).length, (await listing(one, places.at('d1', MODULE, places.otherTenant))).length], [1, 1]);
    findings.same('deleteModule of the first module', await one.deleteModule({ tenant: places.tenant, module: MODULE, ended: notEnded }), { keys: 1, states: 1 });
    findings.same('the other module and tenant after it', [(await listing(one, places.at('d2', OTHER_MODULE))).length, (await listing(one, places.at('d1', MODULE, places.otherTenant))).length], [1, 1]);
    findings.same('a removal of a key never written leaves no state to delete', [await one.write(places.at('d3'), removal('x')), await one.deleteModule({ tenant: places.tenant, module: MODULE, ended: notEnded })], [{ kind: 'written' }, { keys: 0, states: 0 }]);
  },
};

/** Drives `open`'s stores through every case, under tenants of its own made
 *  fresh each run, and removes what it wrote. Answers what differs from what
 *  the kit's stores answer (`found` is empty when the store passes) and what
 *  it could not check. */
export async function checkModuleStateStore(options: StoreCheckOptions): Promise<StoreCheckResult> {
  const one = await options.open();
  const two = await options.open();
  const run = randomUUID();
  const findings = new Findings();
  const tenants: string[] = [];
  try {
    for (const [index, [name, check]] of Object.entries(CASES).entries()) {
      findings.case = name;
      // A tenant of each case's own, so the totals one case reaches are not another's.
      const tenant = `lf-check-${run}-${index}`;
      const otherTenant = `lf-check-${run}-${index}-other`;
      tenants.push(tenant, otherTenant);
      const places: Places = { tenant, otherTenant, at: (stateId, module = MODULE, inTenant = tenant) => ({ tenant: inTenant, stateId, module }) };
      await check({ one, two, places, rounds: options.rounds ?? 50 }, findings).catch((error: unknown) => {
        findings.found.push(`${name}: threw ${error instanceof Error ? `${error.constructor.name}: ${error.message}` : String(error)}`);
      });
    }
  } finally {
    for (const tenant of tenants) {
      for (const module of [MODULE, OTHER_MODULE]) {
        await one.deleteModule({ tenant, module, ended: notEnded }).catch((error: unknown) => {
          findings.found.push(`cleanup: deleting what the check wrote for ${module} in tenant ${tenant} threw ${error instanceof Error ? `${error.constructor.name}: ${error.message}` : String(error)}`);
        });
      }
    }
  }
  return { found: findings.found, notChecked: findings.notChecked };
}

/** For a test that wants the names of the cases a store is driven through. */
export const STORE_CHECK_CASES: readonly string[] = Object.keys(CASES);
