// The Rust checker's stamps as the TypeScript reads them: each a path and
// exactly one fact, as the engine's `join_check` holds them
// (crates/movement-engine/src/program.rs).

import * as fs from 'node:fs';
import * as path from 'node:path';

import { STAMP_FACTS, stampOf } from '../rust_checker';

describe('a stamp from the Rust checker', () => {
  it('reads each fact', () => {
    expect(stampOf({ path: '/statements/2/body/0', opensWaits: ['Interactions'] })).toEqual({ path: '/statements/2/body/0', opensWaits: ['Interactions'] });
    expect(stampOf({ file: 'lib/waits', path: '/statements/2/body/1/value/await/source', listsFirst: true })).toEqual({
      file: 'lib/waits',
      path: '/statements/2/body/1/value/await/source',
      listsFirst: true,
    });
    expect(stampOf({ path: '/statements/2/body/0/write/target', writtenType: 'Companies' })).toEqual({ path: '/statements/2/body/0/write/target', writtenType: 'Companies' });
    expect(stampOf({ path: '/statements/3/params/0', carriedAwaits: { Deal: ['Changes', 'Notes'] } })).toEqual({ path: '/statements/3/params/0', carriedAwaits: { Deal: ['Changes', 'Notes'] } });
    expect(() => stampOf({ path: '/statements/3/params/0', carriedAwaits: { Deal: 'Changes' } })).toThrow('the Rust checker answered a stamp that stamps nothing');
    const nodeSchema = { fields: { Approve: 'boolean' } };
    expect(stampOf({ path: '/statements/3/body/0/value/write/fields/1/value', nodeSchema })).toEqual({ path: '/statements/3/body/0/value/write/fields/1/value', nodeSchema });
  });

  it('reads the keys each type test of a condition resolved to', () => {
    const isKeys = [{ type: { name: 'Deals' }, keys: ['tblA'] }];
    expect(stampOf({ path: '/statements/2/body/0/arms/0/condition', isKeys })).toEqual({ path: '/statements/2/body/0/arms/0/condition', isKeys });
    expect(() => stampOf({ path: '/statements/2/body/0/arms/0/condition', isKeys: [{ type: { name: 'Deals' }, keys: 'tblA' }] })).toThrow(
      'the Rust checker answered a stamp that stamps nothing',
    );
  });

  it('reads the type a node field or a type argument resolved to', () => {
    const resolvedType = { kind: 'enum', options: ['Won', 'Lost'] };
    expect(stampOf({ path: '/statements/3/root/fields/0', resolvedType })).toEqual({ path: '/statements/3/root/fields/0', resolvedType });
    expect(stampOf({ path: '/statements/3/root/fields/1', resolvedType: null })).toEqual({ path: '/statements/3/root/fields/1', resolvedType: null });
    expect(() => stampOf({ path: '/statements/3/root/fields/0', resolvedType: 3 })).toThrow('the Rust checker answered a stamp that stamps nothing');
  });

  it('carries the members of each record a resolved type holds, which the run holds an extracted value to', () => {
    const resolvedType = { kind: 'record', position: { kind: 'position', position: 'money' } };
    const heldRecords = { positions: { money: { amount: 'number', currency: 'text' } }, unions: {} };
    expect(stampOf({ path: '/statements/3/root/fields/0', resolvedType, heldRecords })).toEqual({ path: '/statements/3/root/fields/0', resolvedType, heldRecords });
    expect(() => stampOf({ path: '/statements/3/root/fields/0', resolvedType, heldRecords: 3 })).toThrow('the Rust checker answered a stamp whose held records are not a map');
  });

  it('accepts exactly the facts the Rust checker writes', () => {
    const source = fs.readFileSync(path.resolve(__dirname, '../../../../crates/movement-checker/src/answer.rs'), 'utf8');
    const body = /fn stamp_json\([\s\S]*?\n}\n/.exec(source)?.[0];
    expect(body).toBeDefined();
    // `file` names a library's stamp; it is the site, not a fact. `heldRecords`
    // goes beside `resolvedType`, never alone: part of that fact.
    const written = [...(body ?? '').matchAll(/stamp\["(\w+)"\] =/g)].map((fact) => fact[1]).filter((name) => name !== 'file' && name !== 'heldRecords');
    expect([...STAMP_FACTS].sort()).toEqual([...written].sort());
    // Each arm writes its fact in place: an arm that hands the stamp to a
    // helper would write one this test cannot see.
    const arms = [...(body ?? '').matchAll(/StampKind::\w+/g)].length;
    expect(arms).toBe(written.length);
  });

  it('accepts exactly the facts the engine reads', () => {
    const source = fs.readFileSync(path.resolve(__dirname, '../../../../crates/movement-engine/src/program.rs'), 'utf8');
    const list = /const FACTS: \[&str; \d+\] = \[([^\]]*)\]/.exec(source)?.[1];
    expect(list).toBeDefined();
    const read = [...(list ?? '').matchAll(/"(\w+)"/g)].map((fact) => fact[1]);
    expect([...STAMP_FACTS].sort()).toEqual([...read].sort());
  });

  it('refuses a stamp of more than one fact, naming them', () => {
    expect(() => stampOf({ path: '/statements/2/body/0', opensWaits: ['Interactions'], listsFirst: true })).toThrow(
      'the Rust checker answered a stamp of more than one fact (opensWaits, listsFirst)',
    );
  });

  it('refuses a stamp of no fact', () => {
    expect(() => stampOf({ path: '/statements/2/body/0' })).toThrow('the Rust checker answered a stamp that stamps nothing');
  });
});
