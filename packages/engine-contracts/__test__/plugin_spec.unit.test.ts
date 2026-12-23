// A plugin declares what the checker and a host may rely on: that it is pure
// (same arguments, same answer until the host says otherwise) and for how long
// an answer may be kept. Absent is not pure.

import { LANGUAGE_VERSION, checkSourceInRust, type CatalogSnapshot } from 'movement-lang';

import { expressionTypeSchema, type ExpressionType } from '../catalog';
import { pluginSpecOf, pluginSpecsOf, type PluginDeclaration } from '../plugin_spec';
import { WirePluginSpec } from '../protocol';

const declaration = (more: Partial<PluginDeclaration> = {}): PluginDeclaration => ({
  priced: false,
  signature: {
    name: 'is-member',
    description: 'Whether the address belongs to a member.',
    params: [{ name: 'email', type: { kind: 'string' }, required: true, description: 'The address.' }],
    dataDependency: 'none',
    additions: {},
    effects: {},
    output: { kind: 'value', type: { kind: 'boolean' } },
  },
  ...more,
});

describe('a plugin declares itself pure', () => {
  it('a_plugin_declares_itself_pure_with_a_maximum_age', () => {
    const spec = pluginSpecOf(declaration({ pure: true, maxAgeSeconds: 60 }));
    expect(spec.pure).toBe(true);
    expect(spec.maxAgeSeconds).toBe(60);
    expect(WirePluginSpec.safeParse(spec).success).toBe(true);
  });

  it('absent means not pure, and says nothing of an age', () => {
    const spec = pluginSpecOf(declaration());
    expect(spec).not.toHaveProperty('pure');
    expect(spec).not.toHaveProperty('maxAgeSeconds');
  });

  it('a pure plugin may omit its age', () => {
    expect(pluginSpecOf(declaration({ pure: true }))).not.toHaveProperty('maxAgeSeconds');
  });

  it('refuses an age without purity at the boundary', () => {
    const wire = { args: ['email'], priced: false, argTypes: {}, maxAgeSeconds: 60 };
    const refused = WirePluginSpec.safeParse(wire);
    expect(refused.success).toBe(false);
    expect(JSON.stringify(refused.error?.issues)).toContain("'maxAgeSeconds' is the age of a pure plugin's answer");
    expect(WirePluginSpec.safeParse({ ...wire, pure: false }).success).toBe(false);
    expect(WirePluginSpec.safeParse({ ...wire, pure: true }).success).toBe(true);
  });

  it('refuses an age that is not a whole number of seconds above zero', () => {
    const wire = { args: [], priced: false, argTypes: {}, pure: true };
    for (const maxAgeSeconds of [0, -1, 1.5]) expect(WirePluginSpec.safeParse({ ...wire, maxAgeSeconds }).success).toBe(false);
  });
});

describe('a plugin argument may ask for a brand', () => {
  it('a branded argument type rides a wire spec to the checker untouched', () => {
    const email = { kind: 'branded', of: 'text', brands: ['claim:email/address'] };
    const parsed = WirePluginSpec.parse({ args: ['email'], priced: false, argTypes: { email }, pure: true });
    expect(parsed.argTypes.email).toEqual(email);
  });
});

describe('a TypeScript plugin declaration may ask for a brand', () => {
  const brand = (name: string): ExpressionType => ({ kind: 'branded', of: { kind: 'string' }, brands: [name] });
  const email = brand('claim:email/address');
  const phone = brand('claim:phone/e164');
  const withParam = (type: ExpressionType): PluginDeclaration =>
    declaration({ signature: { ...declaration().signature, name: 'is-member', params: [{ name: 'email', type, required: true, description: 'The address.' }] } });

  it('projects a branded parameter to the catalog branded type', () => {
    const spec = pluginSpecOf(withParam(email));
    expect(spec.argTypes?.email).toEqual({ kind: 'branded', of: 'text', brands: ['claim:email/address'] });
    expect(WirePluginSpec.safeParse(spec).success).toBe(true);
  });

  it('projects a union of branded types to the catalog union', () => {
    const spec = pluginSpecOf(withParam({ kind: 'union', of: [email, phone] }));
    expect(spec.argTypes?.email).toEqual({
      kind: 'union',
      of: [
        { kind: 'branded', of: 'text', brands: ['claim:email/address'] },
        { kind: 'branded', of: 'text', brands: ['claim:phone/e164'] },
      ],
    });
    expect(WirePluginSpec.parse(spec).argTypes.email).toEqual(spec.argTypes?.email);
  });

  it('a plugin declared this way makes the Rust checker refuse plain text with MOV_BRAND_REQUIRED', () => {
    const plugins = pluginSpecsOf([withParam({ kind: 'union', of: [email, phone] })]);
    const snapshot = { adapters: {}, credentials: {}, plugins: { is_member: { ...plugins.is_member, package: '@lf-platform/team' } } } as unknown as CatalogSnapshot;
    const check = (argument: string) =>
      checkSourceInRust(`import { \`@lf-platform/team\` as t } from plugins\nr = t.isMember(${argument})\n`, snapshot, { languageVersion: LANGUAGE_VERSION });
    const refused = check('"a@x.com"').filter((d) => d.code === 'MOV_BRAND_REQUIRED');
    expect(refused).toHaveLength(1);
    expect(refused[0].message).toContain('text & Brand<"claim:email/address"> | text & Brand<"claim:phone/e164">');
  });
});

describe('a TypeScript plugin declaration may answer a typed record', () => {
  const userFor = (optional?: boolean): PluginDeclaration =>
    declaration({
      pure: true,
      signature: {
        ...declaration().signature,
        name: 'user-for',
        params: [{ name: 'claim', type: { kind: 'string' }, required: true, description: 'The claim.' }],
        output: {
          kind: 'record',
          fields: {
            Id: { type: { kind: 'string' } },
            Email: { type: { kind: 'branded', of: { kind: 'string' }, brands: ['claim:email/address'] } },
            Name: { type: { kind: 'string' }, optional: true },
            Level: { type: { kind: 'enum', values: ['read', 'write', 'admin'] } },
          },
          ...(optional === undefined ? {} : { optional }),
        },
      },
    });

  it('a record output that may answer none projects to the catalog record type, maybe absent', () => {
    const spec = pluginSpecOf(userFor(true));
    expect(spec.output).toEqual({
      kind: 'record',
      fields: {
        Id: 'text',
        Email: { kind: 'branded', of: 'text', brands: ['claim:email/address'] },
        Name: { kind: 'maybeAbsent', of: 'text' },
        Level: { kind: 'enum', options: ['read', 'write', 'admin'] },
      },
      maybeAbsent: true,
    });
    expect(WirePluginSpec.safeParse(spec).success).toBe(true);
  });

  it('a record output that always answers one says nothing of absence', () => {
    expect(pluginSpecOf(userFor()).output).not.toHaveProperty('maybeAbsent');
    expect(pluginSpecOf(userFor(false)).output).not.toHaveProperty('maybeAbsent');
  });

  it('the Rust checker reads its fields, and a field of an answer that may be none only with ?.', () => {
    const plugins = pluginSpecsOf([userFor(true)]);
    const snapshot = { adapters: {}, credentials: {}, plugins: { user_for: { ...plugins.user_for, package: '@lf-platform/team' } } } as unknown as CatalogSnapshot;
    const check = (read: string) =>
      checkSourceInRust(`import { \`@lf-platform/team\` as t } from plugins\nfunction go() {\n  u = t.userFor("a@x.com")\n  level = ${read}\n  return level\n}\n`, snapshot, { languageVersion: LANGUAGE_VERSION }).map((d) => d.code);
    expect(check('u.Level')).toContain('MOV_ABSENT_REQUIRED');
    expect(check('u?.Level')).toEqual([]);
    expect(check('u?.Rank')).toContain('MOV_UNKNOWN_PROPERTY');
  });
});

const checkerOf = (declared: PluginDeclaration) => {
  const plugins = pluginSpecsOf([declared]);
  const snapshot = { adapters: {}, credentials: {}, plugins: { convert: { ...plugins.convert, package: '@lf-platform/team' } } } as unknown as CatalogSnapshot;
  return (call: string, before = ''): string[] =>
    checkSourceInRust(`import { \`@lf-platform/team\` as t } from plugins\nexport function go(): <number> {\n${before}  usd = ${call}\n  return usd\n}\n`, snapshot, {
      languageVersion: LANGUAGE_VERSION,
    })
      .filter((d) => d.severity === undefined)
      .map((d) => `${d.code}: ${d.message}`);
};

describe('a TypeScript plugin declaration may take one record, with members that may be left out', () => {
  const convertInput: ExpressionType = {
    kind: 'record',
    fields: { amount: { kind: 'number' }, base: { kind: 'string' }, date: { kind: 'date' }, note: { kind: 'string' } },
    optional: ['note'],
  };
  const convert = (input: ExpressionType = convertInput): PluginDeclaration =>
    declaration({
      pure: true,
      signature: {
        ...declaration().signature,
        name: 'convert',
        params: [{ name: 'input', type: input, required: true, description: 'What to convert.' }],
        output: { kind: 'value', type: { kind: 'number' } },
      },
    });

  it('projects the record to a dict that names its members, an optional one maybe absent', () => {
    const spec = pluginSpecOf(convert());
    expect(spec.requiredArgs).toEqual(['input']);
    expect(spec.argTypes?.input).toEqual({
      kind: 'dict',
      of: 'json',
      shape: { amount: 'number', base: 'text', date: 'date', note: { kind: 'maybeAbsent', of: 'text' } },
    });
    expect(WirePluginSpec.safeParse(spec).success).toBe(true);
  });

  it('projects a record inside a member to a nested dict', () => {
    const spec = pluginSpecOf(convert({ kind: 'record', fields: { inner: { kind: 'record', fields: { x: { kind: 'number' } }, optional: ['x'] } } }));
    expect(spec.argTypes?.input).toEqual({
      kind: 'dict',
      of: 'json',
      shape: { inner: { kind: 'dict', of: 'json', shape: { x: { kind: 'maybeAbsent', of: 'number' } } } },
    });
  });

  it('a record with nothing optional names every member as required', () => {
    const spec = pluginSpecOf(convert({ kind: 'record', fields: { amount: { kind: 'number' } } }));
    expect(spec.argTypes?.input).toEqual({ kind: 'dict', of: 'json', shape: { amount: 'number' } });
  });

  it('refuses a name in optional that is not one of the fields', () => {
    expect(expressionTypeSchema.safeParse({ kind: 'record', fields: { amount: { kind: 'number' } }, optional: ['note'] }).success).toBe(false);
    expect(expressionTypeSchema.safeParse(convertInput).success).toBe(true);
  });

  it('a record output keeps its fields as before', () => {
    const spec = pluginSpecOf(
      declaration({ signature: { ...declaration().signature, output: { kind: 'value', type: convertInput } } }),
    );
    expect(spec.output).toEqual({ kind: 'value', type: 'json' });
  });

  describe('as the Rust checker reads it', () => {
    const check = checkerOf(convert());
    const day = 'date: Date.today("UTC")';

    it('takes every member', () => expect(check(`t.convert({ amount: 100, base: "PLN", ${day}, note: "x" })`)).toEqual([]));
    it('takes the call without the optional member', () => expect(check(`t.convert({ amount: 100, base: "PLN", ${day} })`)).toEqual([]));
    it('names a member of the wrong type', () => {
      const [found, ...rest] = check(`t.convert({ amount: "PLN", base: "PLN", ${day} })`);
      expect(rest).toEqual([]);
      expect(found).toMatch(/^MOV_CALL_ARG_TYPE:.*'amount'.*number/);
    });
    it('takes null for an optional member: the language reads null and absent as one value', () => {
      expect(check(`t.convert({ amount: 100, base: "PLN", ${day}, note: null })`)).toEqual([]);
    });
    it('refuses null for a required member', () => {
      const [found, ...rest] = check(`t.convert({ amount: null, base: "PLN", ${day} })`);
      expect(rest).toEqual([]);
      expect(found).toMatch(/^MOV_CALL_ARG_TYPE:.*its key 'amount' is required, but null is absent/);
    });
    it('names a member the record does not have, with the nearest it does', () => {
      const [found, ...rest] = check(`t.convert({ amount: 100, base: "PLN", ${day}, notes: "x" })`);
      expect(rest).toEqual([]);
      expect(found).toMatch(/has no key 'notes' — did you mean 'note'\?/);
    });
    it('names a member the record does not have', () => {
      const [found, ...rest] = check(`t.convert({ amount: 100, base: "PLN", ${day}, memo: "x" })`);
      expect(rest).toEqual([]);
      expect(found).toMatch(/^MOV_CALL_ARG_TYPE:.*has no key 'memo'/);
    });
    it('names a required member left out', () => {
      const [found, ...rest] = check(`t.convert({ amount: 100, ${day} })`);
      expect(rest).toEqual([]);
      expect(found).toContain("missing the key 'base'");
    });
  });

  it('names the bad name when a name in optional is not a field', () => {
    const refused = expressionTypeSchema.safeParse({ kind: 'record', fields: { amount: { kind: 'number' } }, optional: ['note'] });
    expect(JSON.stringify(refused.error?.issues)).toContain("'note'");
    expect(() => pluginSpecOf(convert({ kind: 'record', fields: { amount: { kind: 'number' } }, optional: ['note'] }))).toThrow(/'note'/);
  });

  describe('a member of more than one type', () => {
    const either: ExpressionType = { kind: 'union', of: [{ kind: 'string' }, { kind: 'number' }] };
    const withEither = (optional: string[] = []) => convert({ kind: 'record', fields: { v: either, w: { kind: 'number' } }, optional });

    it('declares without throwing, and projects to one of those types', () => {
      expect(pluginSpecOf(withEither()).argTypes?.input).toEqual({
        kind: 'dict',
        of: 'json',
        shape: { v: { kind: 'union', of: ['text', 'number'] }, w: 'number' },
      });
    });

    it('an optional one is maybe absent over the union', () => {
      expect(pluginSpecOf(withEither(['v'])).argTypes?.input).toEqual({
        kind: 'dict',
        of: 'json',
        shape: { v: { kind: 'maybeAbsent', of: { kind: 'union', of: ['text', 'number'] } }, w: 'number' },
      });
    });

    describe('as the Rust checker reads it', () => {
      const check = checkerOf(withEither(['v']));
      it('takes either type, and the call without the optional one', () => {
        expect(check('t.convert({ v: "a", w: 1 })')).toEqual([]);
        expect(check('t.convert({ v: 1, w: 1 })')).toEqual([]);
        expect(check('t.convert({ w: 1 })')).toEqual([]);
      });
      it('names a type that is neither', () => {
        const [found, ...rest] = check('t.convert({ v: true, w: 1 })');
        expect(rest).toEqual([]);
        expect(found).toMatch(/^MOV_CALL_ARG_TYPE:.*its key 'v' takes number \| text, but the value given for it is boolean/);
      });
    });
  });

  describe('a list of records', () => {
    const item: ExpressionType = { kind: 'record', fields: { sku: { kind: 'string' }, qty: { kind: 'number' } } };
    const itemShape = { kind: 'dict', of: 'json', shape: { sku: 'text', qty: 'number' } };

    it('as a member keeps the records members', () => {
      const spec = pluginSpecOf(convert({ kind: 'record', fields: { items: { kind: 'list', element: item } } }));
      expect(spec.argTypes?.input).toEqual({ kind: 'dict', of: 'json', shape: { items: { kind: 'list', of: itemShape } } });
    });

    it('as the input keeps the records members', () => {
      expect(pluginSpecOf(convert({ kind: 'list', element: item })).argTypes?.input).toEqual({ kind: 'list', of: itemShape });
    });

    it('a list of scalars is as it was', () => {
      expect(pluginSpecOf(convert({ kind: 'list', element: { kind: 'string' } })).argTypes?.input).toEqual({ kind: 'list', of: 'text' });
    });

    describe('as the Rust checker reads it, against a function with the same parameter', () => {
      const asked = checkerOf(convert({ kind: 'list', element: item }));
      const viaFunction = (call: string): string[] =>
        checkSourceInRust(
          `export function conv(items: <{ sku: text, qty: number }[]>): <number> {\n  return 1\n}\nexport function go(): <number> {\n${call}\n}\n`,
          { adapters: {}, credentials: {}, plugins: {} } as unknown as CatalogSnapshot,
          { languageVersion: LANGUAGE_VERSION },
        ).map((d) => d.code);
      const via = (list: string) => `  xs = ${list}\n`;

      it('a right list is clean, for both', () => {
        expect(asked(`t.convert(xs)`, via('[{ sku: "a", qty: 1 }]'))).toEqual([]);
        expect(viaFunction(`${via('[{ sku: "a", qty: 1 }]')}  return conv(xs)`)).toEqual([]);
      });
      it('a wrong member inside the list is named, for both', () => {
        const [found, ...rest] = asked(`t.convert(xs)`, via('[{ sku: "a", qty: "x" }]'));
        expect(rest).toEqual([]);
        expect(found).toMatch(/^MOV_CALL_ARG_TYPE:.*\{ sku: text, qty: number \}\[\].*a member's key 'qty' takes number, but the value given for it is text/);
        expect(viaFunction(`${via('[{ sku: "a", qty: "x" }]')}  return conv(xs)`)).toEqual(['MOV_CALL_ARG_TYPE']);
      });
      it('a record missing a member is named, for both', () => {
        expect(asked(`t.convert(xs)`, via('[{ sku: "a" }]')).map((m) => m.split(':')[0])).toEqual(['MOV_CALL_ARG_TYPE']);
        expect(viaFunction(`${via('[{ sku: "a" }]')}  return conv(xs)`)).toEqual(['MOV_CALL_ARG_TYPE']);
      });
    });
  });
});

describe('every call the docs show is one the checker accepts', () => {
  // `docs/writing-a-module.md`, the handbook's anatomy chapter and the CHANGELOG
  // declare this record and call it these ways.
  const documented = declaration({
    signature: {
      ...declaration().signature,
      name: 'convert',
      params: [
        {
          name: 'input',
          required: true,
          type: {
            kind: 'record',
            fields: { amount: { kind: 'number' }, base: { kind: 'string' }, target: { kind: 'string' }, note: { kind: 'string' } },
            optional: ['note'],
          },
        },
      ],
      output: { kind: 'value', type: { kind: 'number' } },
    },
  });
  const check = checkerOf(documented);

  it('the record with every required member, and with the optional one too', () => {
    expect(check('t.convert({ amount: 100, base: "PLN", target: "USD" })')).toEqual([]);
    expect(check('t.convert({ amount: 100, base: "PLN", target: "USD", note: "x" })')).toEqual([]);
  });

  it('the contract page spells the same input as a dict with a shape, and its call is accepted', () => {
    const shaped = { kind: 'dict', of: 'json', shape: { amount: 'number', base: 'text', note: { kind: 'maybeAbsent', of: 'text' } } };
    const snapshot = {
      adapters: {},
      credentials: {},
      plugins: { convert: { args: ['input'], requiredArgs: ['input'], priced: false, argTypes: { input: shaped }, output: { kind: 'value', type: 'number' }, package: '@lf-platform/team' } },
    } as unknown as CatalogSnapshot;
    const found = checkSourceInRust(
      'import { `@lf-platform/team` as t } from plugins\nexport function go(): <number> {\n  usd = t.convert({ amount: 100, base: "PLN" })\n  return usd\n}\n',
      snapshot,
      { languageVersion: LANGUAGE_VERSION },
    );
    expect(found).toEqual([]);
  });

  it('a list of records written inside the call, as the docs show it', () => {
    const item: ExpressionType = { kind: 'record', fields: { sku: { kind: 'string' }, qty: { kind: 'number' } } };
    const withLines = checkerOf(
      declaration({
        signature: {
          ...declaration().signature,
          name: 'convert',
          params: [{ name: 'input', required: true, type: { kind: 'record', fields: { lines: { kind: 'list', element: item } } } }],
          output: { kind: 'value', type: { kind: 'number' } },
        },
      }),
    );
    expect(withLines('t.convert({ lines: [{ sku: "a", qty: 1 }] })')).toEqual([]);
    expect(withLines('t.convert({ lines: [{ sku: "a", qty: "1" }] })')[0]).toContain("its key 'lines' takes { sku: text, qty: number }[]");
  });

  it('the texts the docs quote are the checker\'s', () => {
    expect(check('t.convert({ amount: "PLN", base: "PLN", target: "USD" })')[0]).toContain(
      "'t.convert' expects { amount: number, base: text, target: text, note?: text } for 'input' (argument 1), and its key 'amount' takes number, but the value given for it is text",
    );
    expect(check('t.convert({ amount: 100, base: "PLN", target: "USD", notes: "x" })')[0]).toContain("which has no key 'notes' — did you mean 'note'?");
  });
});
