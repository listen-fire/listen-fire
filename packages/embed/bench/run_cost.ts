// What the embedded host costs per run and per call of a function handed to
// `map`, on fixed programs and a notes system faked in process (no network).
// Tooling, not a test: in no test set and not in CI. Run it with
// `pnpm --filter @listen-fire/embed bench` on a quiet machine; it prints
// medians.
//
//  1. `run`: one unchanged program of about 130 lines, run through the
//     host's run entry `--runs` times (default 20); the time per run after
//     the first. `wake`: the same program waiting an hour after its first
//     lines, run until it parks and then woken by the host's tick, `--runs`
//     times; the time per wake after the first.
//  2. `map`: `map` three deep, the innermost over `--members` members (a
//     comma list, default 24; the outer two over 24), with a one expression
//     body, run `--repeats` times (default 5); the time per call, every call
//     of the three levels counted, on the host as it is (it can cancel a
//     run, so its runs are asked); then the same with a cancel gate of the
//     embedder's own beside the host's, with how many times it is asked per run.
//
//  3. `nested`: `filter` and `map` nested over a list of 20 parents of 24
//     members each, a few expressions in the innermost body (the shape of
//     reading every engine's 24 routes each minute); the time per run and
//     per call of a function handed to `filter` or `map`.
//  4. `collection`: a run that reads a whole collection of a faked CRM
//     (`--records` deals, default 400) and folds it; the time per run and per
//     call.
//
//   pnpm --filter @listen-fire/embed bench [--only run|wake|map|nested|collection]
//     [--runs 20] [--repeats 5] [--members 24,48,96] [--records 400]
//     [--engine-build speed|small]
//
// `--engine-build small` runs everything on the size build of the engine file,
// through the host's `engineBuild` option.

import type { Adapter } from 'movement-engine/public/adapter';
import { BASE_RUNTIME_CAPABILITIES, makeStablePosition } from 'engine-contracts';
import { defineModule, type AdapterModuleMethods, type ModuleContext } from 'module-kit';

import { createEmbeddedHost, type EmbeddedHost, type EmbeddedHostOptions } from '..';

let engineBuild: EmbeddedHostOptions['engineBuild'];

const TENANT = 'bench';

/** Notes faked in process: `Note` with a title, a score and a tag; every write kept. */
function notesModule(written: unknown[]) {
  const fields = [
    ...['Title', 'Tag'].map((name) => ({ fieldId: name, displayName: name, kind: 'string' as const, writable: true, required: false })),
    { fieldId: 'Score', displayName: 'Score', kind: 'number' as const, writable: true, required: false },
  ];
  const create = (_ctx: ModuleContext): AdapterModuleMethods => {
    const adapter: Adapter = {
      adapterType: 'notes',
      supportedTriggers: ['webhook'],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [{ typeId: 'Note', displayName: 'Note', readable: true, writable: true }],
      describe: async (typeId) => (typeId === 'Note' ? { typeId, displayName: 'Note', fields, references: [] } : null),
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async () => null,
      getRelated: async () => [],
      createRecord: async ({ recordType, fields: given }) => {
        written.push(given);
        return { adapterType: 'notes', externalId: `note-${written.length}`, recordType, data: { ...given } };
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
    name: '@bench/notes',
    manifest: {
      adapterType: 'notes',
      displayName: 'Notes',
      description: 'A notes service, faked.',
      supportedTriggers: ['webhook'],
      methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord'],
      declaredCredentials: ['notes'],
      introspectedSchema: true,
    },
    credentials: [{ name: 'notes', kind: 'static', fields: [{ name: 'book' }] }],
    create,
  });
}

/** About 130 lines: helpers of text and number, branches, a small `map`, two writes. */
export const LONG_PROGRAM = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function clamp(value: <number>, low: <number>, high: <number>): <number> {
  if (value < low) { return low }
  if (value > high) { return high }
  return value
}

function grade(score: <number>): <text> {
  if (score >= 90) { return "A" }
  if (score >= 80) { return "B" }
  if (score >= 70) { return "C" }
  if (score >= 60) { return "D" }
  return "F"
}

function weight(tag: <text>): <number> {
  if (tag == "urgent") { return 3 }
  if (tag == "soon") { return 2 }
  if (tag == "later") { return 1 }
  return 0
}

function label(title: <text>, tag: <text>): <text> {
  shown = Text.trim(title)
  if (Text.length(shown) == 0) { return "[\${tag}] untitled" }
  return "[\${tag}] \${shown}"
}

function scoreOf(base: <number>, tag: <text>): <number> {
  boosted = base + weight(tag) * 5
  return clamp(boosted, 0, 100)
}

function summary(a: <number>, b: <number>, c: <number>, d: <number>): <text> {
  total = a + b + c + d
  mean = total / 4
  return "mean \${mean} over 4"
}

function initials(name: <text>): <text> {
  parts = Text.split(name, " ")
  firsts = map(parts, (p) => Text.slice(p, 0, 1))
  return Text.join(firsts, "")
}

function banner(who: <text>, when: <text>): <text> {
  letters = initials(who)
  line = "\${letters} at \${when}"
  if (Text.length(line) > 40) {
    return Text.slice(line, 0, 40)
  }
  return line
}

function noteOf(best: <number>): <text> {
  if (best > 50) {
    return "best \${best}"
  } else {
    return "none past fifty"
  }
}

function parity(n: <number>): <text> {
  if (n % 2 == 0) { return "even" }
  return "odd"
}

function band(n: <number>): <text> {
  if (n < 10) { return "low" }
  if (n < 50) { return "middle" }
  return "high"
}

function describeNumber(n: <number>): <text> {
  return "\${n} is \${parity(n)} and \${band(n)}"
}

function tagOf(n: <number>): <text> {
  if (n % 3 == 0) { return "urgent" }
  if (n % 3 == 1) { return "soon" }
  return "later"
}

function titleOf(n: <number>, who: <text>): <text> {
  return label("note \${n} for \${who}", tagOf(n))
}

function spread(a: <number>, b: <number>): <number> {
  if (a > b) { return a - b }
  return b - a
}

function verdict(gap: <number>): <text> {
  if (gap == 0) { return "level" }
  if (gap < 20) { return "close" }
  return "apart"
}

function report(run: <manual-[:Invocations]->>) {
  who = "Ada Lovelace"
  when = "Monday"
  head = banner(who, when)
  one = scoreOf(72, "urgent")
  two = scoreOf(55, "soon")
  three = scoreOf(91, "later")
  four = scoreOf(40, "none")
  scores = [one, two, three, four]
  grades = map(scores, (s) => grade(s))
  line = summary(one, two, three, four)
  a = describeNumber(one)
  b = describeNumber(two)
  c = describeNumber(three)
  d = describeNumber(four)
  t1 = titleOf(1, who)
  t2 = titleOf(2, who)
  t3 = titleOf(3, who)
  best = clamp(one, two, three)
  note = noteOf(best)
  gap = verdict(spread(one, four))
  joined = Text.join(grades, ",")
  write book-[:Note]-> { Title: t1, Tag: tagOf(1), Score: one }
  write book-[:Note]-> { Title: t2, Tag: tagOf(2), Score: two }
  return "\${head}; \${line}; \${joined}; \${a}; \${b}; \${c}; \${d}; \${t3}; \${note}; \${gap}"
}

listen to manual-[:Invocations]-> fire report
`;

/** `[0, 1, …, n - 1]` as program text. */
function numbersTo(n: number): string {
  return `[${Array.from({ length: n }, (_, i) => i).join(', ')}]`;
}

/** `map` three deep: 24 by 24 by `members`, a one expression body. */
export function nestedMapProgram(members: number): string {
  return `function grid(run: <manual-[:Invocations]->>) {
  outer = ${numbersTo(24)}
  inner = ${numbersTo(members)}
  cube = map(outer, (a) => map(outer, (b) => map(inner, (c) => a * b + c)))
  return count(cube) * count(outer) * count(inner)
}

listen to manual-[:Invocations]-> fire grid
`;
}

const PARENTS = 20;
const ROUTES = 24;

/** The member at `route` of parent `parent`: fixed, so every run reads the same list. */
function routeValue(parent: number, route: number): number {
  return (parent * 5 + route * 3) % 97;
}

/** Whether the innermost `filter` keeps a member: the program's `r % 7 != 0`. */
function kept(value: number): boolean {
  return value % 7 !== 0;
}

/** `filter` and `map` nested over `PARENTS` parents of `ROUTES` members each. */
export function nestedFilterMapProgram(): string {
  const parents = Array.from({ length: PARENTS }, (_, p) => {
    const routes = Array.from({ length: ROUTES }, (_, r) => routeValue(p, r));
    return `{ Name: "Tracker ${p + 1}", Value: [${routes.join(', ')}] }`;
  });
  return `function sweep(run: <manual-[:Invocations]->>) {
  ops = [${parents.join(',\n    ')}]
  scored = map(filter(ops, (p) => count(p.Value) > 0), (p) => map(filter(p.Value, (r) => r % 7 != 0), (r) => {
    lift = r * 3 + 1
    band = lift > 40 ? lift - 40 : lift
    return band + count(p.Value)
  }))
  return count(scored) * count(ops)
}

listen to manual-[:Invocations]-> fire sweep
`;
}

/** Calls of a function handed to `filter` or `map`, by the program above. */
function nestedFilterMapCalls(): number {
  let calls = PARENTS * 2;
  for (let p = 0; p < PARENTS; p += 1) {
    const routes = Array.from({ length: ROUTES }, (_, r) => routeValue(p, r));
    calls += routes.length + routes.filter(kept).length;
  }
  return calls;
}

/** A CRM faked in process: `Deals`, each with a name, a stage and an amount. */
function crmModule(records: number) {
  const stages = ['Open', 'Won', 'Lost', 'Open', 'Open'];
  const deals = Array.from({ length: records }, (_, i) => ({ Name: `Deal ${i + 1}`, Stage: stages[i % stages.length] ?? 'Open', Amount: ((i * 37) % 1000) + 10 }));
  const fields = [
    ...['Name', 'Stage'].map((name) => ({ fieldId: name, displayName: name, kind: 'string' as const, writable: false, required: false })),
    { fieldId: 'Amount', displayName: 'Amount', kind: 'number' as const, writable: false, required: false },
  ];
  const create = (_ctx: ModuleContext): AdapterModuleMethods => {
    const adapter: Adapter = {
      adapterType: 'crm',
      supportedTriggers: ['webhook'],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [{ typeId: 'Deals', displayName: 'Deals', readable: true, writable: false }],
      describe: async (typeId) => (typeId === 'Deals' ? { typeId, displayName: 'Deals', fields, references: [] } : null),
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async ({ position, fieldId }) => {
        const data = position.identity.kind === 'stable' ? position.identity.data : undefined;
        return data !== null && typeof data === 'object' ? (Reflect.get(data, fieldId) ?? null) : null;
      },
      getRelated: async ({ fieldId, direction }) => {
        if (direction !== 'outgoing' || fieldId !== 'Deals') return [];
        return deals.map((deal, i) => ({ position: makeStablePosition({ adapterType: 'crm', recordType: 'Deals', recordId: `deal-${i + 1}`, data: { ...deal } }) }));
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
  return {
    module: defineModule({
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
    }),
    deals,
  };
}

/** Walks every deal, keeps those not lost, and folds their amounts. */
const COLLECTION_PROGRAM = `import { crm } from adapters
import { north } from credentials

book = connect crm using north

function fold(run: <manual-[:Invocations]->>) {
  deals = book-[:Deals]->
  live = filter(deals, (d) => d.Stage != "Lost")
  values = map(live, (d) => d.Amount * 2 + Text.length(d.Name))
  return Number.sum(values)
}

listen to manual-[:Invocations]-> fire fold
`;

function median(values: number[]): number {
  const sorted = [...values].sort((x, y) => x - y);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1 ? (sorted[middle] ?? 0) : ((sorted[middle - 1] ?? 0) + (sorted[middle] ?? 0)) / 2;
}

async function timed(work: () => Promise<void>): Promise<number> {
  const started = process.hrtime.bigint();
  await work();
  return Number(process.hrtime.bigint() - started) / 1e6;
}

/** A cancel gate that never cancels and counts how often it is asked. */
function countingGate() {
  const gate = { asked: 0 };
  const cancel = {
    cancelled: async () => (gate.asked += 1, false),
    cancelledNow: async () => (gate.asked += 1, false),
  };
  return { gate, cancel };
}

async function hostWith(
  name: string,
  source: string,
  options: { cancel?: ReturnType<typeof countingGate>['cancel']; module?: ReturnType<typeof notesModule> | ReturnType<typeof crmModule>['module'] } = {},
): Promise<EmbeddedHost> {
  const { cancel } = options;
  const notes = options.module ?? notesModule([]);
  const host = createEmbeddedHost({ modules: [notes], engineBuild, ...(cancel !== undefined ? { engine: { control: { cancel } } } : {}) });
  await host.connect(TENANT, { name: 'north', module: notes, credential: { book: 'bench' } });
  const saved = await host.save(TENANT, { name, source });
  if (!('saved' in saved) || saved.saved !== true) throw new Error(`${name} did not save: ${JSON.stringify(saved)}`);
  return host;
}

/** One run of `program`, refused unless it succeeds and returns `returns` when given. */
async function runOnce(host: EmbeddedHost, program: string, returns?: unknown): Promise<void> {
  const outcomes = await host.run(TENANT, { program, seed: 1, readsReturned: returns !== undefined });
  const [only] = outcomes;
  if (outcomes.length !== 1 || only === undefined || !only.outcome.ok) throw new Error(`${program} failed: ${JSON.stringify(outcomes)}`);
  if (returns !== undefined && only.outcome.returned !== returns) throw new Error(`${program} returned ${JSON.stringify(only.outcome.returned)}, not ${JSON.stringify(returns)}`);
}

async function benchRun(runs: number): Promise<void> {
  const host = await hostWith('report', LONG_PROGRAM);
  const first = await timed(() => runOnce(host, 'report'));
  const after: number[] = [];
  for (let i = 1; i < runs; i += 1) after.push(await timed(() => runOnce(host, 'report')));
  console.log(`run: ${LONG_PROGRAM.split('\n').length} lines; first ${first.toFixed(2)} ms; median after the first ${median(after).toFixed(2)} ms over ${after.length}`);
}

/** The program above, waiting an hour once it has its head line. */
const WAKE_PROGRAM = LONG_PROGRAM.replace('  head = banner(who, when)\n', '  head = banner(who, when)\n  await sleep(1h)\n');

async function benchWake(runs: number): Promise<void> {
  const host = await hostWith('sleeper', WAKE_PROGRAM);
  let clock = Date.now();
  const wakes: number[] = [];
  for (let i = 0; i < runs; i += 1) {
    const [parked] = await host.run(TENANT, { program: 'sleeper', seed: 1 });
    if (parked === undefined || !parked.outcome.ok || !parked.outcome.parked) throw new Error(`sleeper did not park: ${JSON.stringify(parked)}`);
    clock += 2 * 3600 * 1000;
    const started = process.hrtime.bigint();
    const stepped = await host.tick(new Date(clock));
    wakes.push(Number(process.hrtime.bigint() - started) / 1e6);
    const [woken] = stepped;
    if (stepped.length !== 1 || woken === undefined || !woken.outcome.ok || woken.outcome.parked) throw new Error(`the wake did not finish the run: ${JSON.stringify(stepped)}`);
  }
  // The first wake in a process is cold, as the first run is.
  console.log(`wake: ${WAKE_PROGRAM.split('\n').length} lines; first ${(wakes[0] ?? 0).toFixed(2)} ms; median after the first ${median(wakes.slice(1)).toFixed(2)} ms over ${wakes.length - 1}`);
}

async function benchMap(members: number, repeats: number): Promise<void> {
  const host = await hostWith('grid', nestedMapProgram(members));
  const calls = 24 + 24 * 24 + 24 * 24 * members;
  // The ranges are as long as the count of calls says.
  await runOnce(host, 'grid', 24 * 24 * members);
  const times: number[] = [];
  for (let i = 0; i < repeats; i += 1) times.push(await timed(() => runOnce(host, 'grid')));
  const run = median(times);
  console.log(`map: 24 x 24 x ${members}, ${calls} calls; median run ${run.toFixed(1)} ms; ${((run * 1000) / calls).toFixed(2)} us per call over ${repeats}`);

  // The same, per call, with the embedder's own gate asked after the host's.
  const { gate, cancel } = countingGate();
  const cancellable = await hostWith('grid', nestedMapProgram(members), { cancel });
  await runOnce(cancellable, 'grid', 24 * 24 * members);
  const askedPerRun = gate.asked;
  const cancellableTimes: number[] = [];
  for (let i = 0; i < repeats; i += 1) cancellableTimes.push(await timed(() => runOnce(cancellable, 'grid')));
  const cancellableRun = median(cancellableTimes);
  console.log(
    `map, with an embedder's gate: median run ${cancellableRun.toFixed(1)} ms; ${((cancellableRun * 1000) / calls).toFixed(2)} us per call over ${repeats}; ` +
      `${askedPerRun} cancel questions per run, one per ${(calls / Math.max(askedPerRun, 1)).toFixed(0)} calls`,
  );
}

async function benchNested(repeats: number): Promise<void> {
  const host = await hostWith('sweep', nestedFilterMapProgram());
  const calls = nestedFilterMapCalls();
  await runOnce(host, 'sweep', PARENTS * PARENTS);
  const times: number[] = [];
  for (let i = 0; i < repeats; i += 1) times.push(await timed(() => runOnce(host, 'sweep')));
  const run = median(times);
  console.log(`nested: filter and map over ${PARENTS} parents of ${ROUTES} members, ${calls} calls; median run ${run.toFixed(2)} ms; ${((run * 1000) / calls).toFixed(2)} us per call over ${repeats}`);
}

async function benchCollection(records: number, repeats: number): Promise<void> {
  const { module, deals } = crmModule(records);
  const host = await hostWith('fold', COLLECTION_PROGRAM, { module });
  const live = deals.filter((deal) => deal.Stage !== 'Lost');
  const total = live.reduce((sum, deal) => sum + deal.Amount * 2 + deal.Name.length, 0);
  // Every record is filtered, and each kept one folded.
  const calls = deals.length + live.length;
  await runOnce(host, 'fold', total);
  const times: number[] = [];
  for (let i = 0; i < repeats; i += 1) times.push(await timed(() => runOnce(host, 'fold')));
  const run = median(times);
  console.log(`collection: ${records} records read and folded, ${calls} calls; median run ${run.toFixed(2)} ms; ${((run * 1000) / calls).toFixed(2)} us per call over ${repeats}`);
}

function readOptions(argv: string[]) {
  const value = (flag: string): string | undefined => {
    const at = argv.indexOf(flag);
    return at === -1 ? undefined : argv[at + 1];
  };
  const only = value('--only');
  if (only !== undefined && only !== 'run' && only !== 'wake' && only !== 'map' && only !== 'nested' && only !== 'collection') {
    throw new Error(`--only takes run, wake, map, nested or collection, not ${only}`);
  }
  const asked = value('--engine-build');
  const build: EmbeddedHostOptions['engineBuild'] = asked === 'speed' ? 'speed' : asked === 'small' ? 'small' : undefined;
  if (asked !== undefined && build === undefined) throw new Error(`--engine-build takes speed or small, not ${asked}`);
  return {
    only,
    build,
    runs: Number(value('--runs') ?? 20),
    repeats: Number(value('--repeats') ?? 5),
    members: (value('--members') ?? '24').split(',').map(Number),
    records: Number(value('--records') ?? 400),
  };
}

async function main(): Promise<void> {
  const options = readOptions(process.argv.slice(2));
  engineBuild = options.build;
  console.log(`engine build: ${engineBuild ?? 'speed (the default)'}`);
  const wanted = (name: string) => options.only === undefined || options.only === name;
  if (wanted('run')) await benchRun(options.runs);
  if (wanted('wake')) await benchWake(options.runs);
  if (wanted('map')) for (const members of options.members) await benchMap(members, options.repeats);
  if (wanted('nested')) await benchNested(options.repeats);
  if (wanted('collection')) await benchCollection(options.records, options.repeats);
}

main().catch((error: unknown) => {
  console.error(error);
  process.exit(1);
});
