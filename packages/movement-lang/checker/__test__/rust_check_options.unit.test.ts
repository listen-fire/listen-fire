// What the TypeScript binding hands the Rust checker and reads back beyond a
// diagnostic's code and message: the plugin a host limits a listen's senders
// with (`limitingFunction`), which puts the check in an open listen's fix on
// an upgrade, the library a diagnostic came from (`file`), and where a source
// that does not parse was refused (`loc`).

import { LANGUAGE_VERSION } from '../../language_version';
import type { CatalogSnapshot } from '../../service/snapshot';
import { RustCheckRefused, checkAnswerInRust, checkSourceInRust } from '../rust_checker';

const EMAIL = { kind: 'branded', of: 'text', brands: ['claim:email/address'] };

// Read as a host reads a snapshot it was sent.
const SNAPSHOT: CatalogSnapshot = JSON.parse(JSON.stringify({
  adapters: {
    slack: {
      canFire: true,
      constructionArgs: [],
      listensLimitedBefore: '0.16.0',
      schemas: {
        '': {
          positions: { Message: { properties: { Channel: 'text', 'User Email': EMAIL }, edges: {} } },
          collections: { Messages: { target: 'Message', listenable: true, delivery: 'connection' } },
          writableRoots: {},
        },
      },
    },
  },
  credentials: {},
  plugins: {
    '@lf-platform/team/isMember': {
      args: ['e'],
      priced: false,
      requiredArgs: ['e'],
      argTypes: { e: EMAIL },
      effects: {},
      output: { kind: 'value', type: 'boolean' },
      package: '@lf-platform/team',
      name: 'isMember',
      pure: true,
      maxAgeSeconds: 300,
    },
  },
  files: { 'lib/broken': { source: 'export function helper( {' } },
}));

const SLACK = 'import { slack } from adapters\ns = connect slack\nfunction f(m: <s-[:Message]->>) { return m.Channel }\nlisten to s-[m:Messages]-> fire f\n';

describe('the Rust checker through its binding', () => {
  it('offers an open listen the check that calls the limiting function, only when the host names it', () => {
    const upgrading = { languageVersion: LANGUAGE_VERSION, upgradingFrom: '0.15.3' };
    const open = (limitingFunction?: string) =>
      checkSourceInRust(SLACK, SNAPSHOT, { ...upgrading, ...(limitingFunction !== undefined ? { limitingFunction } : {}) }).filter((d) => d.code === 'MOV_LISTEN_NOW_OPEN');
    expect(open()).toEqual([expect.objectContaining({ severity: 'warning', upgrade: true })]);
    expect(open()[0]).not.toHaveProperty('fix');
    const fix = open('@lf-platform/team/isMember')[0]?.fix;
    expect(fix?.safe).toBeUndefined();
    expect(fix?.edits.map((edit) => edit.text)).toEqual([
      '\nimport { `@lf-platform/team` as team } from plugins',
      's-[m:Messages WHERE team.isMember(m.`User Email`)]->',
    ]);
  });

  it('narrows a value tested on the left of `&&` in an `if` condition, for an index read and a call', () => {
    const source =
      'import { slack } from adapters\ns = connect slack\nfunction low(t: <text>) { return Text.lower(t) }\nfunction go() {\n  l = s-[h:Messages ORDER BY h.Channel]->\n' +
      '  if (l[0] != null && l[0].Channel == "x") { return 1 }\n  if (l[0] != null && low(l[0].Channel) == "x") { return 2 }\n  return 0\n}\n';
    const errors = checkSourceInRust(source, SNAPSHOT, { languageVersion: LANGUAGE_VERSION }).filter((d) => d.severity === undefined);
    expect(errors).toEqual([]);
    const refused = checkSourceInRust(source.replace('l[0] != null && low', 'l[1] != null && low'), SNAPSHOT, { languageVersion: LANGUAGE_VERSION }).filter((d) => d.severity === undefined);
    expect(refused.map((d) => d.code)).toEqual(['MOV_ABSENT_REQUIRED']);
  });

  it('refuses a source that does not parse at its line and column, from the check and its answer alike', () => {
    const broken = 'function f() {\n  x = \n}\n';
    for (const check of [checkSourceInRust, checkAnswerInRust]) {
      let refused: unknown;
      try {
        check(broken, SNAPSHOT, { languageVersion: LANGUAGE_VERSION });
      } catch (error) {
        refused = error;
      }
      expect(refused).toBeInstanceOf(RustCheckRefused);
      expect(refused).toMatchObject({ message: "Expected a value after '=' at line 2, column 7", loc: { line: 2, col: 7 } });
    }
  });

  it('refuses a snapshot that does not load at no place in the source', () => {
    let refused: unknown;
    try {
      checkSourceInRust('function f() {}\n', JSON.parse('{"adapters": 1}'), { languageVersion: LANGUAGE_VERSION });
    } catch (error) {
      refused = error;
    }
    if (!(refused instanceof RustCheckRefused)) throw new Error(`not a refusal: ${String(refused)}`);
    expect(refused.loc).toBeUndefined();
  });

  it("answers each function's walks from a connection, and none written in text", () => {
    const source =
      'import { slack } from adapters\ns = connect slack\nfunction f() {\n  n = count(s-[m:Messages WHERE m.Channel == "general"]->)\n  t = "s-[m:Messages]->"\n  return n\n}\n';
    const answer = checkAnswerInRust(source, SNAPSHOT, { languageVersion: LANGUAGE_VERSION });
    expect(answer.diagnostics.filter((d) => d.severity === undefined)).toEqual([]);
    expect(answer.walks).toEqual([
      {
        movement: 'f',
        connection: 's',
        adapter: 'slack',
        hops: [
          {
            edge: 'Messages',
            from: '',
            to: 'Message',
            alias: 'm',
            filter: { type: 'compare', op: 'eq', left: { type: 'edge_property', propertyTypeId: 'Channel', fieldOnly: true }, right: { type: 'static', value: 'general' } },
          },
        ],
        span: { start: { line: 4, col: 7 }, end: expect.any(Object) },
      },
    ]);
  });

  it("names the library a diagnostic came from in `file`", () => {
    const found = checkSourceInRust('import { helper } from "lib/broken"\nfunction go(t: <text>) {\n  x = 1\n}\n', SNAPSHOT, { languageVersion: LANGUAGE_VERSION });
    expect(found).toEqual([expect.objectContaining({ code: 'MOV_IMPORT_FILE_INVALID', file: 'lib/broken' })]);
  });
});
