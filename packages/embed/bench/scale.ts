// How the engine's list work grows with the list, through the embedded host,
// on a CRM faked in process (no network). Tooling, not a test: in no test set
// and not in CI. Run it on a quiet machine:
//
//   pnpm --filter @listen-fire/embed bench:scale [--only flat|composed|depends|limits]
//     [--ids map,reduce,...] [--sizes 1000,10000,100000] [--cap 30]
//     [--out rows.jsonl] [--python python.json]
//
// Each cell times a program with the operation and the same program without
// it, a warm run then repeats, the minimum of each; the figure is
// microseconds a member: the difference over the members. It prints a row a
// cell, then a markdown table: each size's figure, the growth (the slope of
// time against size on a log scale from 1,000 members up: 1 grows with the
// list, 2 with its square), the engine's memory high water mark at the
// largest size, and Python's figure at 10,000 when `--python` names the
// output of `scale_python.py` (beside this file; it needs only Python 3).
// A cell predicted to pass `--cap` seconds is not run ("gave up"), and a row
// stops after a cell that passed it.

import { appendFileSync } from 'node:fs';
import { readFileSync } from 'node:fs';
import { loadavg } from 'node:os';

import type { Adapter } from 'movement-engine/public/adapter';
import { BASE_RUNTIME_CAPABILITIES, makeStablePosition } from 'engine-contracts';
import { defineModule, type AdapterModuleMethods, type ModuleContext } from 'module-kit';

import { createEmbeddedHost, type EmbeddedHost } from '..';

// Every engine instance made during a run, so its memory's high water mark
// can be read after.
const memories: WebAssembly.Memory[] = [];
const RealInstance = WebAssembly.Instance;
Object.defineProperty(WebAssembly, 'Instance', {
  value: new Proxy(RealInstance, {
    construct(target, args) {
      const instance = new target(args[0], args[1]);
      const memory = Object.values(instance.exports).find((value): value is WebAssembly.Memory => value instanceof WebAssembly.Memory);
      if (memory !== undefined) memories.push(memory);
      return instance;
    },
  }),
});

const TENANT = 'bench';

function crmModule(records: number, wide: number) {
  const stages = ['Open', 'Won', 'Lost', 'Open', 'Open'];
  const deals = Array.from({ length: records }, (_, i) => ({ Name: `Deal ${i + 1}`, Stage: stages[i % stages.length] ?? 'Open', Amount: ((i * 37) % 1000) + 10 }));
  const text = (name: string) => ({ fieldId: name, displayName: name, kind: 'string' as const, writable: false, required: false });
  const fields = [text('Name'), text('Stage'), { fieldId: 'Amount', displayName: 'Amount', kind: 'number' as const, writable: false, required: false }];
  const wideFields = [...fields, ...Array.from({ length: 17 }, (_, i) => text(`F${i}`))];
  const wideRows = Array.from({ length: wide }, (_, i) => {
    const row: Record<string, unknown> = { Name: `Deal ${i + 1}`, Stage: 'Open', Amount: ((i * 37) % 1000) + 10 };
    for (let f = 0; f < 17; f += 1) row[`F${f}`] = `value ${f} of ${i}`;
    return row;
  });
  const create = (_ctx: ModuleContext): AdapterModuleMethods => {
    const adapter: Adapter = {
      adapterType: 'crm',
      supportedTriggers: ['webhook'],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [
        { typeId: 'Deals', displayName: 'Deals', readable: true, writable: false },
        { typeId: 'Wide', displayName: 'Wide', readable: true, writable: false },
      ],
      describe: async (typeId) =>
        typeId === 'Deals' ? { typeId, displayName: 'Deals', fields, references: [] } : typeId === 'Wide' ? { typeId, displayName: 'Wide', fields: wideFields, references: [] } : null,
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async ({ position, fieldId }) => {
        const data = position.identity.kind === 'stable' ? position.identity.data : undefined;
        return data !== null && typeof data === 'object' ? (Reflect.get(data, fieldId) ?? null) : null;
      },
      getRelated: async ({ fieldId, direction }) => {
        if (direction !== 'outgoing') return [];
        if (fieldId === 'Deals') return deals.map((deal, i) => ({ position: makeStablePosition({ adapterType: 'crm', recordType: 'Deals', recordId: `deal-${i + 1}`, data: { ...deal } }) }));
        if (fieldId === 'Wide') return wideRows.map((row, i) => ({ position: makeStablePosition({ adapterType: 'crm', recordType: 'Wide', recordId: `wide-${i + 1}`, data: { ...row } }) }));
        return [];
      },
      createRecord: async () => {
        throw new Error('not used');
      },
      updateRecord: async () => {
        throw new Error('not used');
      },
      deleteRecord: async () => {
        throw new Error('not used');
      },
    };
    return adapter;
  };
  return defineModule({
    kind: 'adapter',
    name: '@bench/crm',
    manifest: {
      adapterType: 'crm',
      displayName: 'CRM',
      description: 'A CRM, faked.',
      supportedTriggers: ['webhook'],
      methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated'],
      declaredCredentials: ['crm'],
      introspectedSchema: true,
    },
    credentials: [{ name: 'crm', kind: 'static', fields: [{ name: 'book' }] }],
    create,
  });
}

const wrap = (body: string, extra = '') => `import { crm } from adapters
import { north } from credentials

book = connect crm using north
${extra}
function go(run: <manual-[:Invocations]->>) {
${body}
}

listen to manual-[:Invocations]-> fire go
`;

// Lists made without calling a function per member.
const NUMS = (n: number) => `  xs = Text.toCodePoints(Text.concat(Text.repeat("ABCDEFGHIJ", ${Math.floor(n / 10)}), "${'ABCDEFGHIJ'.slice(0, n % 10)}"))\n`;
const TEXTS = (n: number) => `  ts = Text.toGraphemes(Text.repeat("ABCDEFGHIJ", ${Math.max(1, Math.round(n / 10))}))\n`;
const REC3 = (n: number) => `  rs = List.repeat({ Name: "Deal", Stage: "Open", Amount: 5 }, ${n})\n`;
const REC20 = (n: number) =>
  `  rs = List.repeat({ Name: "Deal", Stage: "Open", Amount: 5, ${Array.from({ length: 17 }, (_, i) => `F${i}: "value ${i}"`).join(', ')} }, ${n})\n`;
const PAIRS = (n: number) => `${NUMS(n)}  ps = List.zip(xs, xs)\n`;
const BIGTEXT = (n: number) => `  big = Text.repeat("Deal 1234,", ${n})\n`;
const NONE = (_n: number) => '';

interface Cell {
  id: string;
  /** The whole program, where the operation is not one statement of `go`. */
  program?: (v: number, withOp: boolean) => string;
  setup: (n: number) => string;
  op: (n: number) => string;
  extra?: (n: number) => string;
  members?: (n: number) => number;
  records?: (n: number) => number;
  wide?: (n: number) => number;
  /** The row of Python's figures it compares with, where not its own id. */
  python?: string;
}

const SIZES = [10, 100, 1000, 10000, 100000];

const flat: Cell[] = [
  { id: 'map', setup: NUMS, op: () => `  ys = map(xs, (x) => x + 1)\n  return count(ys)` },
  { id: 'filter', setup: NUMS, op: () => `  ys = filter(xs, (x) => x % 2 == 0)\n  return count(ys)` },
  { id: 'reduce', setup: NUMS, op: () => `  return reduce(xs, (c, x) => c + x, 0)` },
  { id: 'reduce no start', setup: NUMS, op: () => `  return reduce(xs, (c, x) => c + x) ?? 0`, python: 'reduce' },
  { id: 'List.indexMap', setup: NUMS, op: () => `  return count(List.indexMap(xs, (x, i) => x + i))` },
  { id: 'List.indexFold', setup: NUMS, op: () => `  return List.indexFold(xs, (c, x, i) => c + i, 0)`, python: 'reduce' },
  { id: 'List.map2', setup: NUMS, op: () => `  return count(List.map2(xs, xs, (a, b) => a + b))` },
  { id: 'List.mapFold', setup: NUMS, op: () => `  return count(List.mapFold(xs, (c, x) => [c + x, x], 0)[1])` },
  { id: 'List.reduceRight', setup: NUMS, op: () => `  return List.reduceRight(xs, (c, x) => c + x, 0)`, python: 'reduce' },
  { id: 'List.foldUntil (never done)', setup: NUMS, op: () => `  return List.foldUntil(xs, (c, x) => { return { value: c + x, done: false } }, 0)`, python: 'reduce' },
  { id: 'List.scan', setup: NUMS, op: () => `  return count(List.scan(xs, (c, x) => c + x, 0))` },
  { id: 'List.takeWhile (all kept)', setup: NUMS, op: () => `  return count(List.takeWhile(xs, (x) => x > 0))` },
  { id: 'List.dropWhile (all dropped)', setup: NUMS, op: () => `  return count(List.dropWhile(xs, (x) => x > 0))` },
  { id: 'List.chunk', setup: NUMS, op: () => `  return count(List.chunk(xs, (x) => x % 2))` },
  { id: 'List.flatMap', setup: NUMS, op: () => `  return count(List.flatMap(xs, (x) => [x]))` },
  { id: 'Number.range (fold)', setup: NONE, op: (n) => `  return Number.range(0, ${n}, (c, i) => c + i, 0)` },
  { id: 'Number.sort', setup: NUMS, op: () => `  return count(Number.sort(xs))` },
  { id: 'Number.sort desc', setup: NUMS, op: () => `  return count(Number.sort(xs, { order: "desc" }))` },
  { id: 'Number.sort by key', setup: REC3, op: () => `  return count(Number.sort(rs, (r) => r.Amount))` },
  { id: 'Text.sort', setup: TEXTS, op: () => `  return count(Text.sort(ts))` },
  { id: 'count', setup: NUMS, op: () => `  return count(xs)` },
  { id: 'List.includes (absent)', setup: NUMS, op: () => `  return List.includes(xs, 999) ? 1 : 0` },
  { id: 'first(filter) find one', setup: NUMS, op: () => `  return first(filter(xs, (x) => x == 74)) ?? 0`, python: 'filter' },
  { id: 'List.keyFind (absent)', setup: PAIRS, op: () => `  return List.keyFind(ps, 999) ?? 0` },
  { id: 'List.flat two lists', setup: NUMS, op: () => `  return count(List.flat([xs, xs]))` },
  { id: 'List.compact add one', setup: NUMS, op: () => `  return count(List.compact(xs, 1))` },
  { id: 'xs[i] one index', setup: NUMS, op: (n) => `  return xs[${Math.floor(n / 2)}] ?? 0` },
  { id: 'xs[i] 100 indexes', setup: NUMS, op: (n) => `  return ${Array.from({ length: 100 }, (_, i) => `(xs[${Math.floor((n * i) / 100)}] ?? 0)`).join(' + ')}` },
  { id: 'first', setup: NUMS, op: () => `  return first(xs) ?? 0` },
  { id: 'List.last', setup: NUMS, op: () => `  return List.last(xs) ?? 0` },
  { id: 'List.take half', setup: NUMS, op: (n) => `  return count(List.take(xs, ${Math.floor(n / 2)}))` },
  { id: 'List.drop half', setup: NUMS, op: (n) => `  return count(List.drop(xs, ${Math.floor(n / 2)}))` },
  { id: 'List.rest', setup: NUMS, op: () => `  return count(List.rest(xs) ?? [])` },
  { id: 'List.split', setup: NUMS, op: (n) => `  return count(List.split(xs, ${Math.floor(n / 2)})[0])` },
  { id: 'List.reverse', setup: NUMS, op: () => `  return count(List.reverse(xs))` },
  { id: 'List.distinct', setup: NUMS, op: () => `  return count(List.distinct(xs))` },
  { id: 'List.groupBy', setup: NUMS, op: () => `  return count(Dict.keys(List.groupBy(xs, (x) => "\${x}")))` },
  { id: 'List.zip', setup: NUMS, op: () => `  return count(List.zip(xs, xs))` },
  { id: 'List.sizedChunk 10', setup: NUMS, op: () => `  return count(List.sizedChunk(xs, 10))` },
  { id: 'List.windowBy2', setup: NUMS, op: () => `  return count(List.windowBy2(xs))` },
  { id: 'List.intersperse', setup: NUMS, op: () => `  return count(List.intersperse(xs, 0))` },
  { id: 'List.shuffle', setup: NUMS, op: () => `  return count(List.shuffle(xs))` },
  { id: 'List.sample 10', setup: NUMS, op: () => `  return count(List.sample(xs, 10))` },
  { id: 'List.repeat', setup: NONE, op: (n) => `  return count(List.repeat(1, ${n}))` },
  { id: 'Number.sum', setup: NUMS, op: () => `  return Number.sum(xs)` },
  { id: 'Number.largest', setup: NUMS, op: () => `  return Number.largest(xs) ?? 0` },
  { id: 'Text.split', setup: BIGTEXT, op: () => `  return count(Text.split(big, ","))` },
  { id: 'Text.join', setup: TEXTS, op: () => `  return Text.length(Text.join(ts, ","))` },
  { id: 'Text.toCodePoints (list make)', setup: NONE, op: (n) => `${NUMS(n)}  return count(xs)` },
  { id: 'walk, count', setup: NONE, op: () => `  return count(book-[d:Deals]->)`, records: (n) => n, python: 'count' },
  { id: 'walk, List.from field', setup: NONE, op: () => `  return count(List.from(book-[d:Deals]->.Amount))`, records: (n) => n },
  { id: 'walk WHERE', setup: NONE, op: () => `  return count(book-[d:Deals WHERE d.Amount > 500]->)`, records: (n) => n },
  { id: 'walk WHERE List.includes', setup: NONE, op: () => `  return count(book-[d:Deals WHERE List.includes(["Won", "Lost"], d.Stage)]->)`, records: (n) => n },
  { id: 'walk ORDER BY', setup: NONE, op: () => `  return first(book-[d:Deals ORDER BY d.Amount DESC]->.Amount) ?? 0`, records: (n) => n },
  { id: 'walk ORDER BY LIMIT 10', setup: NONE, op: () => `  return count(book-[d:Deals ORDER BY d.Amount DESC LIMIT 10]->)`, records: (n) => n },
  { id: 'EXISTS (none match)', setup: NONE, op: () => `  return exists(book-[d:Deals WHERE d.Amount > 5000]->) ? 1 : 0`, records: (n) => n },
  { id: 'only pick', setup: NONE, op: () => `  return only(book-[d:Deals WHERE d.Name == "Deal 7"]->)?.Amount ?? 0`, records: (n) => n },
  { id: 'walk block', setup: NONE, op: () => `  vs = book-[d:Deals]-> { return d.Amount }\n  return count(vs)`, records: (n) => n, python: 'walk WHERE' },
  { id: 'map over walk', setup: NONE, op: () => `  return count(map(book-[d:Deals]->, (d) => d.Amount))`, records: (n) => n, python: 'walk WHERE' },
];

const composed: Cell[] = [
  { id: 'map 2 deep', setup: (m) => NUMS(m), op: () => `  ys = map(xs, (a) => map(xs, (b) => a + b))\n  return count(ys)`, members: (m) => m * m + m },
  { id: 'map 3 deep', setup: (m) => NUMS(m), op: () => `  ys = map(xs, (a) => map(xs, (b) => map(xs, (c) => a + b + c)))\n  return count(ys)`, members: (m) => m * m * m + m * m + m },
  { id: 'filter then map', setup: NUMS, op: () => `  ys = map(filter(xs, (x) => x % 2 == 0), (x) => x * 2)\n  return count(ys)` },
  { id: 'fold builds list (List.compact)', setup: NUMS, op: () => `  ys = reduce(xs, (acc, x) => List.compact(acc, x), [0])\n  return count(ys)` },
  { id: 'fold builds list (List.flat)', setup: NUMS, op: () => `  ys = reduce(xs, (acc, x) => List.flat([acc, [x]]), [0])\n  return count(ys)` },
  { id: 'fold builds text (interpolation)', setup: TEXTS, op: () => `  s = reduce(ts, (acc, t) => "\${acc}\${t}", "")\n  return Text.length(s)` },
  { id: 'fold builds text (Text.concat)', setup: TEXTS, op: () => `  s = reduce(ts, (acc, t) => Text.concat(acc, t), "")\n  return Text.length(s)` },
  { id: 'map calls a function', setup: NUMS, op: () => `  ys = map(xs, (x) => inc(x))\n  return count(ys)`, extra: () => `function inc(x: <number>): <number> {\n  return x + 1\n}\n` },
  {
    id: 'map calls a function calling a function',
    setup: NUMS,
    op: () => `  ys = map(xs, (x) => inc2(x))\n  return count(ys)`,
    extra: () => `function inc(x: <number>): <number> {\n  return x + 1\n}\nfunction inc2(x: <number>): <number> {\n  return inc(x) + 1\n}\n`,
  },
  { id: 'map reads a field (3 fields)', setup: REC3, op: () => `  ys = map(rs, (r) => r.Amount)\n  return count(ys)` },
  { id: 'map reads a field (20 fields)', setup: REC20, op: () => `  ys = map(rs, (r) => r.Amount)\n  return count(ys)` },
  { id: 'map returns a 40 character text', setup: NUMS, op: () => `  ys = map(xs, (x) => "Deal number \${x} of the long pipeline xx")\n  return count(ys)` },
  { id: 'map identity (numbers)', setup: NUMS, op: () => `  ys = map(xs, (x) => x)\n  return count(ys)` },
  { id: 'map identity (20 field records)', setup: REC20, op: () => `  ys = map(rs, (r) => r)\n  return count(ys)` },
  { id: 'map over walk, read field (20 fields)', setup: NONE, op: () => `  return count(map(book-[d:Wide]->, (d) => d.Amount))`, wide: (n) => n },
  { id: 'map over walk, read field (3 fields)', setup: NONE, op: () => `  return count(map(book-[d:Deals]->, (d) => d.Amount))`, records: (n) => n },
];
const COMPOSED_SIZES: Record<string, number[]> = { 'map 2 deep': [10, 30, 100, 320], 'map 3 deep': [5, 10, 22, 46] };

// What one member of a 1,000 member map costs, each thing varied alone.
const M = 1000;
const MAP = `  ys = map(xs, (x) => x + 1)\n  return count(ys)`;
const lines = (k: number, f: (i: number) => string) => Array.from({ length: k }, (_, i) => f(i)).join('');
const depends: Array<Cell & { sizes: number[] }> = [
  { id: 'prior statements (maps of 1,000 run before)', sizes: [0, 10, 30, 100], setup: (v) => NUMS(M) + lines(v, (i) => `  p${i} = count(map(xs, (x) => x))\n`), op: () => MAP, members: () => M },
  { id: 'prior answers recorded (walks before)', sizes: [0, 10, 100, 300], setup: (v) => NUMS(M) + lines(v, (i) => `  a${i} = count(book-[d:Deals]->)\n`), op: () => MAP, members: () => M, records: () => 1 },
  { id: 'names in scope', sizes: [0, 10, 100, 1000], setup: (v) => NUMS(M) + lines(v, (i) => `  v${i} = ${i}\n`), op: () => MAP, members: () => M },
  { id: 'large unused list in scope', sizes: [0, 1000, 10000, 100000], setup: (v) => NUMS(M) + `  big = List.repeat(1, ${v})\n`, op: () => MAP, members: () => M },
  { id: 'large unused text in scope', sizes: [0, 10000, 1000000, 10000000], setup: (v) => NUMS(M) + `  big = Text.repeat("x", ${v})\n`, op: () => MAP, members: () => M },
  {
    id: 'program text length (unused functions)',
    sizes: [0, 10, 100, 300],
    setup: () => NUMS(M),
    op: () => MAP,
    members: () => M,
    extra: (v) => lines(v, (i) => `function unused${i}(x: <number>): <number> {\n  y = x * 2 + ${i}\n  return y - 1\n}\n`),
  },
  {
    id: 'body length (statements in the function)',
    sizes: [0, 4, 16, 64],
    setup: () => NUMS(M),
    op: (v) => `  ys = map(xs, (x) => {\n    s0 = x\n${lines(v, (i) => `    s${i + 1} = s${i} + 1\n`)}    return s${v}\n  })\n  return count(ys)`,
    members: () => M,
  },
  {
    id: 'call depth at the map',
    sizes: [0, 4, 16, 30],
    program: (v, withOp) =>
      wrap(
        `  return f0(1)`,
        lines(v, (i) => `function f${i}(k: <number>): <number> {\n  return f${i + 1}(k)\n}\n`) + `function f${v}(k: <number>): <number> {\n${NUMS(M)}${withOp ? MAP : '  return count(xs)'}\n}\n`,
      ),
    setup: () => '',
    op: () => '',
    members: () => M,
  },
  {
    id: 'map nested in a map: inner member cost by outer size',
    sizes: [10, 100, 1000, 10000],
    setup: (v) => NUMS(10) + `  outer = Text.toCodePoints(Text.repeat("A", ${v}))\n`,
    op: () => `  ys = map(outer, (o) => count(map(xs, (x) => x + o)))\n  return count(ys)`,
    members: (v) => v * 10 + v,
  },
];

const limits: Array<[string, string]> = [
  ['List.repeat past the list limit', `  return count(List.repeat(1, 1000001))`],
  ['Text.repeat past the text limit', `  return Text.length(Text.repeat("x", 16777217))`],
  ['list literal of 1,000,001 by flat', `  xs = List.repeat(1, 1000000)\n  return count(List.flat([xs, [1]]))`],
  ['Number.range past the list limit', `  return Number.range(0, 1000001, (c, i) => c + 1, 0)`],
  ['result past the result limit', `  xs = List.repeat("${'x'.repeat(100)}", 700000)\n  return Text.length(Text.join(xs, ""))`],
];

const now = () => Number(process.hrtime.bigint()) / 1e6;
const load = () => (loadavg()[0] ?? 0).toFixed(2);

async function hostFor(source: string, records: number, wide: number): Promise<EmbeddedHost> {
  const crm = crmModule(records, wide);
  const host = createEmbeddedHost({ modules: [crm] });
  await host.connect(TENANT, { name: 'north', module: crm, credential: { book: 'bench' } });
  const saved = await host.save(TENANT, { name: 'go', source });
  if (!('saved' in saved) || saved.saved !== true) throw new Error(`did not save: ${JSON.stringify(saved).slice(0, 2000)}`);
  return host;
}

interface Timed {
  ms: number;
  mem: number;
  returned?: unknown;
  error?: string;
  runs?: number;
}

async function runOnce(host: EmbeddedHost): Promise<Timed> {
  memories.length = 0;
  const started = now();
  const outcomes = await host.run(TENANT, { program: 'go', seed: 1, readsReturned: true });
  const ms = now() - started;
  const mem = Math.max(0, ...memories.map((memory) => memory.buffer.byteLength));
  const [only] = outcomes;
  if (outcomes.length !== 1 || only === undefined) return { ms, mem, error: JSON.stringify(outcomes).slice(0, 1500) };
  if (!only.outcome.ok) return { ms, mem, error: only.outcome.error.slice(0, 1500) };
  return { ms, mem, returned: only.outcome.returned };
}

/** A warm run, then repeats while they are cheap; the minimum. */
async function timeProgram(source: string, records: number, wide: number): Promise<Timed> {
  const host = await hostFor(source, records, wide);
  const first = await runOnce(host);
  if (first.error !== undefined) return first;
  const repeats = first.ms < 1000 ? 5 : first.ms < 8000 ? 2 : 0;
  const times = [first.ms];
  let mem = first.mem;
  for (let i = 0; i < repeats; i += 1) {
    const again = await runOnce(host);
    times.push(again.ms);
    mem = Math.max(mem, again.mem);
  }
  return { ms: Math.min(...times), mem, returned: first.returned, runs: times.length };
}

interface Row {
  id: string;
  n: number;
  members: number;
  skipped?: string;
  baseMs?: number;
  opMs?: number;
  perMemberUs?: number;
  memOp?: number;
  returned?: unknown;
  error?: string;
  load?: string;
  overCap?: boolean;
}

async function runCell(cell: Cell, sizes: number[], capMs: number, emit: (row: Row) => void) {
  let previous: number | undefined;
  let ratio = 10;
  for (const n of sizes) {
    const members = cell.members?.(n) ?? n;
    const predicted = previous === undefined ? 0 : previous * Math.max(ratio, 10) * Math.max(1, ratio / 10);
    if (predicted > capMs) {
      emit({ id: cell.id, n, members, skipped: `predicted ${(predicted / 1000).toFixed(0)} s` });
      continue;
    }
    const records = cell.records?.(n) ?? 0;
    const wide = cell.wide?.(n) ?? 0;
    const extra = cell.extra?.(n) ?? '';
    const base = await timeProgram(cell.program?.(n, false) ?? wrap(`${cell.setup(n)}  return 0`, extra), records, wide);
    const op = await timeProgram(cell.program?.(n, true) ?? wrap(`${cell.setup(n)}${cell.op(n)}`, extra), records, wide);
    const error = op.error ?? base.error;
    emit({
      id: cell.id,
      n,
      members,
      baseMs: base.ms,
      opMs: op.ms,
      perMemberUs: ((op.ms - base.ms) * 1000) / members,
      memOp: op.mem,
      returned: op.returned,
      ...(error !== undefined ? { error } : {}),
      load: load(),
      overCap: op.ms > capMs,
    });
    if (error !== undefined || op.ms > capMs) return;
    if (previous !== undefined) ratio = op.ms / previous;
    previous = op.ms;
  }
}

function figure(x: number): string {
  if (Math.abs(x) >= 100) return x.toFixed(0);
  if (Math.abs(x) >= 10) return x.toFixed(1);
  if (Math.abs(x) >= 1) return x.toFixed(2);
  return x.toFixed(3);
}

/** The slope of the operation's own time against its members, from 1,000 up. */
function growth(cells: Row[]): number | undefined {
  const points = cells.flatMap((c) => (c.opMs !== undefined && c.baseMs !== undefined && c.members >= 900 && c.error === undefined ? [[c.members, Math.max(c.opMs - c.baseMs, 1e-3)] as const] : []));
  const first = points[0];
  const last = points[points.length - 1];
  if (first === undefined || last === undefined || first === last || first[1] < 0.05) return undefined;
  return Math.log(last[1] / first[1]) / Math.log(last[0] / first[0]);
}

function table(rows: Row[], python: Record<string, number>, cells: Cell[]): string {
  const ids = [...new Set(rows.map((r) => r.id))];
  const sizes = [...new Set(rows.map((r) => r.n))].sort((a, b) => a - b);
  const out = [
    `| operation | ${sizes.map((n) => n.toLocaleString('en-GB')).join(' | ')} | growth | Python at 10,000 | times Python | engine memory at the largest (MiB) |`,
    `|---|${sizes.map(() => '---|').join('')}---|---|---|---|`,
  ];
  for (const id of ids) {
    const mine = rows.filter((r) => r.id === id);
    const at = (n: number) => mine.find((r) => r.n === n);
    const shown = sizes.map((n) => {
      const c = at(n);
      if (c === undefined) return '';
      if (c.skipped !== undefined) return 'gave up';
      if (c.error !== undefined) return 'error';
      return `${figure(c.perMemberUs ?? 0)}${c.overCap === true ? ' (over the cap)' : ''}`;
    });
    const slope = growth(mine);
    const py = python[cells.find((c) => c.id === id)?.python ?? id];
    const ten = at(10000)?.perMemberUs;
    const times = py !== undefined && py > 0 && ten !== undefined && ten > 0 ? figure(ten / py) : '';
    const memory = mine.flatMap((r) => (r.memOp !== undefined ? [r.memOp] : [])).pop();
    out.push(
      `| ${id} | ${shown.join(' | ')} | ${slope !== undefined ? figure(slope) : 'flat'} | ${py !== undefined ? figure(py) : ''} | ${times} | ${memory !== undefined ? (memory / 1048576).toFixed(0) : ''} |`,
    );
  }
  return out.join('\n');
}

function option(args: string[], name: string): string | undefined {
  const at = args.indexOf(`--${name}`);
  return at === -1 ? undefined : args[at + 1];
}

async function main() {
  const args = process.argv.slice(2);
  const only = option(args, 'only');
  const ids = option(args, 'ids')?.split(',');
  const sizes = option(args, 'sizes')?.split(',').map(Number);
  const capMs = Number(option(args, 'cap') ?? 30) * 1000;
  const out = option(args, 'out');
  const pythonFile = option(args, 'python');
  const python: Record<string, number> = pythonFile !== undefined ? JSON.parse(readFileSync(pythonFile, 'utf8')).perMemberUs : {};
  const rows: Row[] = [];
  const emit = (row: Row) => {
    rows.push(row);
    if (out !== undefined) appendFileSync(out, `${JSON.stringify(row)}\n`);
    const said =
      row.skipped !== undefined
        ? `gave up (${row.skipped})`
        : `${figure(row.perMemberUs ?? 0)} us a member, ${((row.memOp ?? 0) / 1048576).toFixed(1)} MiB, op ${(row.opMs ?? 0).toFixed(1)} ms, load ${row.load}${row.error !== undefined ? `, ERROR ${row.error.slice(0, 300)}` : ''}`;
    console.log(`${row.id} n=${row.n}: ${said}`);
  };
  const wanted = (cell: Cell) => ids === undefined || ids.includes(cell.id);
  const groups: Array<[string, Cell[], (cell: Cell) => number[]]> = [
    ['flat', flat, () => sizes ?? SIZES],
    ['composed', composed, (cell) => sizes ?? COMPOSED_SIZES[cell.id] ?? SIZES],
    ['depends', depends, (cell) => depends.find((d) => d.id === cell.id)?.sizes ?? []],
  ];
  for (const [group, cells, sized] of groups) {
    if (only !== undefined && only !== group) continue;
    for (const cell of cells) if (wanted(cell)) await runCell(cell, sized(cell), capMs, emit);
  }
  if (only === undefined || only === 'limits') {
    for (const [id, body] of limits) {
      if (ids !== undefined && !ids.includes(id)) continue;
      const timed = await timeProgram(wrap(body), 0, 0);
      console.log(`${id}: ${timed.error ?? JSON.stringify(timed.returned)}`);
    }
  }
  console.log(`\n${table(rows, python, [...flat, ...composed, ...depends])}`);
}

main().then(
  () => process.exit(0),
  (error) => {
    console.error(error);
    process.exit(1);
  },
);
