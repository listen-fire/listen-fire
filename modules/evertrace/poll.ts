// Evertrace's poll (adapter protocol 2.6): Evertrace has no webhooks, so the
// host polls each listenable edge once for every listen sharing a connection
// and a taken filter. `Signals` is each signal created since the cursor;
// `List Entries` is each signal added to a list since it. Each edge keeps its
// own cursor, the newest `createdAt` delivered.
//
// Creation is the ONE "changed since" Evertrace offers, so a listen hears new
// things only: a signal that changes afterwards does not arrive again, and an
// entry that is removed and re-added arrives as the new entry it is.
//
// The module applies the taken filter itself, so every arrival says
// `takenApplied`: `Saved Search` chooses the saved searches read (Evertrace
// applies their rows), `List Name` the lists read, and the rest is judged over
// what came back.

import type { ModuleLog, PollEdgeAnswer, PollEdgeInput } from 'module-kit/define';
import { holds, narrowedTo, takenComparisons, type TakenComparison } from 'module-kit/taken';
import type {
  EvertraceApiClient,
  EvertraceList,
  EvertraceListEntry,
  EvertraceSignal,
} from './api_client';

import { landingFields } from './adapter';
import { narrowsAnything, savedSearchFilter } from './saved_search';
import { EVERTRACE_DEFAULT_SETTINGS, type EvertraceSettings } from './settings';
import {
  EVERTRACE_LIST_ENTRIES_COLLECTION,
  EVERTRACE_LIST_ENTRY_DISPLAY_NAME,
  EVERTRACE_LIST_ENTRY_TYPE_ID,
  EVERTRACE_LIST_NAME_FIELD,
  EVERTRACE_LIST_NAME_FIELD_ID,
  EVERTRACE_SAVED_SEARCH_FIELD,
  EVERTRACE_SAVED_SEARCH_FIELD_ID,
  EVERTRACE_SIGNALS_COLLECTION,
  EVERTRACE_SIGNAL_DISPLAY_NAME,
  EVERTRACE_SIGNAL_TYPE_ID,
  encodeListEntryId,
  type EvertraceCheckpoint,
  type EvertraceGap,
} from './types';

/** An arrival that landed (the gone kind is never a poll's). */
type Arrival = Extract<PollEdgeAnswer['arrivals'][number], { landing: unknown }>;

/** Rows per request. Evertrace's envelope carries no total, so a SHORT page is
 *  the end of the collection. */
const PAGE_SIZE = 100;

/** Saved searches whose stored rows have already been logged, so the raw
 *  vocabulary reaches production logs ONCE per search per process rather than
 *  on every tick. */
const loggedSearches = new Set<string>();

function mark(cursor: unknown): number | undefined {
  if (typeof cursor !== 'object' || cursor === null) return undefined;
  const value: unknown = Reflect.get(cursor, 'createdAfter');
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined;
}

/** The stretches the last poll left unread (see `EvertraceGap`). A cursor this
 *  module did not write holds none. */
function gapsOf(cursor: unknown): EvertraceGap[] {
  if (typeof cursor !== 'object' || cursor === null) return [];
  const value: unknown = Reflect.get(cursor, 'gaps');
  if (!Array.isArray(value)) return [];
  const gaps: EvertraceGap[] = [];
  for (const item of value) {
    if (typeof item !== 'object' || item === null) continue;
    const listId: unknown = Reflect.get(item, 'listId');
    const after: unknown = Reflect.get(item, 'after');
    const before: unknown = Reflect.get(item, 'before');
    const page: unknown = Reflect.get(item, 'page');
    const seenAtBefore: unknown = Reflect.get(item, 'seenAtBefore');
    if (
      typeof listId === 'string' && typeof after === 'number' && typeof before === 'number' && typeof page === 'number' &&
      Array.isArray(seenAtBefore) && seenAtBefore.every((id) => typeof id === 'string')
    ) {
      gaps.push({ listId, after, before, page, seenAtBefore });
    }
  }
  return gaps;
}

/** The texts a taken filter names on `names` (a field by either spelling), and
 *  the taken comparisons that are not about it. A comparison on it that does
 *  not narrow to texts stays with the rest, judged over what came back. */
function split(taken: readonly TakenComparison[], names: readonly string[]): { named: string[]; rest: TakenComparison[] } {
  const named: string[] = [];
  const rest: TakenComparison[] = [];
  for (const comparison of taken) {
    const texts = names.includes(comparison.field) ? narrowedTo(comparison) : undefined;
    if (texts === undefined) rest.push(comparison);
    else named.push(...texts);
  }
  return { named, rest };
}

export async function pollEvertrace(client: EvertraceApiClient, input: PollEdgeInput, options: { log: ModuleLog; settings?: EvertraceSettings }): Promise<PollEdgeAnswer> {
  if (input.edge !== EVERTRACE_SIGNALS_COLLECTION && input.edge !== EVERTRACE_LIST_ENTRIES_COLLECTION) {
    throw new Error(
      `@lf/evertrace: no edge ${input.edge} to poll (its listenable edges are ${EVERTRACE_SIGNALS_COLLECTION} and ${EVERTRACE_LIST_ENTRIES_COLLECTION})`,
    );
  }
  const since = mark(input.cursor);

  // First poll: set the mark to now and deliver nothing. A live listen hears
  // from go-live onward — it never backfills the corpus (which would flood the
  // run on connect). What was there stays reachable by walking `Signals`, or a
  // list's `Entries`.
  if (since === undefined) return { arrivals: [], cursor: { createdAfter: Date.now() } satisfies EvertraceCheckpoint };

  const taken = takenComparisons(input.filter);
  const read =
    input.edge === EVERTRACE_SIGNALS_COLLECTION
      ? await signalArrivals({ client, since, taken, log: options.log })
      : await entryArrivals({ client, since, taken, gaps: gapsOf(input.cursor), pages: (options.settings ?? EVERTRACE_DEFAULT_SETTINGS).listPages });

  // Oldest first — a run processes what Evertrace found in the order it found it.
  read.arrivals.sort((a, b) => (a.occurredAt ?? '').localeCompare(b.occurredAt ?? ''));
  const gaps = read.gaps ?? [];
  return { arrivals: read.arrivals, cursor: { createdAfter: read.newest, ...(gaps.length > 0 ? { gaps } : {}) } satisfies EvertraceCheckpoint };
}

interface Read {
  arrivals: Arrival[];
  /** The newest `createdAt` seen, delivered or not, so none is read again. */
  newest: number;
  /** Stretches of a list this poll did not reach, to be read at the next one. */
  gaps?: EvertraceGap[];
}

/** The signals created since the mark: through each saved search the filter
 *  names (a signal two of them match arrives once), else all of them. */
async function signalArrivals(input: {
  client: EvertraceApiClient;
  since: number;
  taken: readonly TakenComparison[] | undefined;
  log: ModuleLog;
}): Promise<Read> {
  const { named: searches, rest } = split(input.taken ?? [], [EVERTRACE_SAVED_SEARCH_FIELD, EVERTRACE_SAVED_SEARCH_FIELD_ID]);
  const found = new Map<string, { signal: EvertraceSignal; search?: string }>();
  if (searches.length === 0) {
    for (const signal of await signalsSinceCreation({ client: input.client, createdAfter: input.since })) found.set(signal.id, { signal });
  }
  for (const search of searches) {
    for (const signal of await signalsFromSearch({ client: input.client, log: input.log, search, createdAfter: input.since })) {
      if (!found.has(signal.id)) found.set(signal.id, { signal, search });
    }
  }
  const arrivals = [...found.values()]
    .map(({ signal, search }): Arrival => ({
      edge: EVERTRACE_SIGNALS_COLLECTION,
      identity: signal.id,
      landing: {
        recordId: signal.id,
        recordType: EVERTRACE_SIGNAL_DISPLAY_NAME,
        fields: landingFields(EVERTRACE_SIGNAL_TYPE_ID, { ...signal, ...(search !== undefined ? { [EVERTRACE_SAVED_SEARCH_FIELD_ID]: search } : {}) }),
      },
      occurredAt: new Date(signal.createdAt).toISOString(),
      ...(input.taken !== undefined ? { takenApplied: true } : {}),
    }))
    .filter((arrival) => rest.every((comparison) => holds(arrival.landing.fields[comparison.field], comparison)));
  return { arrivals, newest: Math.max(input.since, ...[...found.values()].map(({ signal }) => signal.createdAt)) };
}

/** The entries added since the mark, to each list the filter names (by its
 *  name or its id), else to any list in the workspace. */
async function entryArrivals(input: {
  client: EvertraceApiClient;
  since: number;
  taken: readonly TakenComparison[] | undefined;
  gaps: readonly EvertraceGap[];
  pages: number;
}): Promise<Read> {
  const { named: lists, rest } = split(input.taken ?? [], [EVERTRACE_LIST_NAME_FIELD, EVERTRACE_LIST_NAME_FIELD_ID]);
  const { entries, gaps } = await entriesSinceCreation({ client: input.client, createdAfter: input.since, lists, gaps: input.gaps, pages: input.pages });
  const arrivals = entries
    .map(({ entry, list }): Arrival => ({
      edge: EVERTRACE_LIST_ENTRIES_COLLECTION,
      identity: encodeListEntryId({ listId: entry.listId, entryId: entry.id }),
      landing: {
        recordId: encodeListEntryId({ listId: entry.listId, entryId: entry.id }),
        recordType: EVERTRACE_LIST_ENTRY_DISPLAY_NAME,
        fields: landingFields(EVERTRACE_LIST_ENTRY_TYPE_ID, { ...entry, [EVERTRACE_LIST_NAME_FIELD_ID]: list.name }),
      },
      about: { recordType: EVERTRACE_SIGNAL_DISPLAY_NAME, externalId: entry.signalId },
      occurredAt: new Date(entry.createdAt).toISOString(),
      ...(input.taken !== undefined ? { takenApplied: true } : {}),
    }))
    .filter((arrival) => rest.every((comparison) => holds(arrival.landing.fields[comparison.field], comparison)));
  return { arrivals, newest: Math.max(input.since, ...entries.map(({ entry }) => entry.createdAt)), gaps };
}

/** The unfiltered poll: Evertrace's own `created_after` does the bounding, so
 *  every page is already new. */
async function signalsSinceCreation(input: {
  client: EvertraceApiClient;
  createdAfter: number;
}): Promise<EvertraceSignal[]> {
  const all: EvertraceSignal[] = [];
  for (let page = 1; ; page++) {
    const { data } = await input.client.listSignals({
      filter: { created_after: String(input.createdAfter) },
      page,
      limit: PAGE_SIZE,
    });
    all.push(...data);
    if (data.length < PAGE_SIZE) break;
  }
  return all;
}

/**
 * The saved-search poll. The search's stored filter rows are rebuilt as the
 * `POST /signals` body and the poll adds its own `created_after` — so this is
 * the unfiltered poll with the search's narrowing on top, and the cutoff is
 * the server's rather than an assumption about the order rows come back in.
 */
async function signalsFromSearch(input: {
  client: EvertraceApiClient;
  log: ModuleLog;
  search: string;
  createdAfter: number;
}): Promise<EvertraceSignal[]> {
  const { found, rows, filter, skipped } = await savedSearchFilter(input.client, input.search);

  if (!loggedSearches.has(found.id)) {
    loggedSearches.add(found.id);
    input.log.info(
      `[evertrace] saved search "${found.title}" (${found.id}) rows: ${JSON.stringify(rows)}`,
    );
    if (skipped.length > 0) {
      input.log.info(
        `[evertrace] saved search "${found.title}" (${found.id}) skipped: ${JSON.stringify(skipped)}`,
      );
    }
  }
  if (!narrowsAnything(filter)) {
    // Every row unreadable would otherwise read as "this search matches
    // everything" — say so, rather than delivering the whole feed in silence.
    input.log.warn(
      `[evertrace] saved search "${found.title}" (${found.id}) contributed no filter; ` +
        `polling on the checkpoint alone`,
    );
  }

  const all: EvertraceSignal[] = [];
  for (let page = 1; ; page++) {
    const { data } = await input.client.listSignals({
      filter: { ...filter, created_after: String(input.createdAfter) },
      page,
      limit: PAGE_SIZE,
    });
    all.push(...data);
    if (data.length < PAGE_SIZE) break;
  }
  return all;
}

/**
 * The list-entry read. Entries live under their list — there is no
 * workspace-wide entry listing and no `created_after` on the one there is — so
 * this asks each list in scope for its newest entries first and stops at the
 * mark. No list named covers every list the workspace has.
 *
 * A list with more new entries than `pages` pages hold is read as far as the
 * pages go. The unread stretch (older than the oldest read, newer than the
 * mark) is handed back as a gap, so the checkpoint moves up over what was read
 * and the next poll reads the gap. A request that fails fails the poll, and
 * the checkpoint the engine holds stays as it was.
 */
async function entriesSinceCreation(input: {
  client: EvertraceApiClient;
  createdAfter: number;
  lists: readonly string[];
  gaps: readonly EvertraceGap[];
  pages: number;
}): Promise<{ entries: Array<{ entry: EvertraceListEntry; list: EvertraceList }>; gaps: EvertraceGap[] }> {
  const all = await input.client.listLists();
  const scope = input.lists.length > 0 ? [...new Set(input.lists.map((named) => resolveList(all, named)))] : all;

  const taken = new Map<string, { entry: EvertraceListEntry; list: EvertraceList }>();
  // A gap of a list outside this listen's scope is kept as it is; one of a list that is gone has nothing left to read.
  const gaps: EvertraceGap[] = input.gaps.filter((gap) => all.some((list) => list.id === gap.listId) && !scope.some((list) => list.id === gap.listId));
  const stillOpen = input.gaps.filter((gap) => scope.some((list) => list.id === gap.listId));

  for (const list of scope) {
    const fresh = await readNewest({ client: input.client, list, after: input.createdAfter, pages: input.pages });
    for (const entry of fresh.entries) taken.set(entryKey(entry), { entry, list });
    if (fresh.gap !== undefined) gaps.push(fresh.gap);
    for (const gap of stillOpen.filter((open) => open.listId === list.id)) {
      const drained = await readGap({ client: input.client, list, gap, pages: input.pages });
      for (const entry of drained.entries) taken.set(entryKey(entry), { entry, list });
      if (drained.gap !== undefined) gaps.push(drained.gap);
    }
  }
  return { entries: [...taken.values()], gaps };
}

const entryKey = (entry: EvertraceListEntry): string => encodeListEntryId({ listId: entry.listId, entryId: entry.id });

async function readPage(client: EvertraceApiClient, list: EvertraceList, page: number): Promise<EvertraceListEntry[]> {
  const { data } = await client.listListEntries(list.id, { page, limit: PAGE_SIZE, sortBy: 'entry_created_at', sortOrder: 'desc' });
  return data;
}

/** The oldest of `entries`, and the ids of those made at that very time. */
function oldestOf(entries: readonly EvertraceListEntry[]): { before: number; seenAtBefore: string[] } {
  const before = Math.min(...entries.map((entry) => entry.createdAt));
  return { before, seenAtBefore: entries.filter((entry) => entry.createdAt === before).map((entry) => entry.id) };
}

/** Newest first from page 1 to the mark, or to the last page there is room for. */
async function readNewest(input: {
  client: EvertraceApiClient;
  list: EvertraceList;
  after: number;
  pages: number;
}): Promise<{ entries: EvertraceListEntry[]; gap?: EvertraceGap }> {
  const entries: EvertraceListEntry[] = [];
  for (let page = 1; page <= input.pages; page++) {
    const data = await readPage(input.client, input.list, page);
    entries.push(...data.filter((entry) => entry.createdAt > input.after));
    if (data.length < PAGE_SIZE || data.some((entry) => entry.createdAt <= input.after)) return { entries };
  }
  return { entries, gap: { listId: input.list.id, after: input.after, ...oldestOf(entries), page: input.pages + 1 } };
}

/**
 * The stretch a past poll left: entries made after `gap.after` and before
 * `gap.before` (those at `before` itself not yet delivered). Entries come and
 * go while the stretch waits, so the page numbers have moved. The read starts
 * one page before the page that was next and steps back until a page holds an
 * entry made at or after `before` (one already delivered): that proves the
 * read began above the unread part, so nothing between was skipped. An entry
 * read twice is dropped by its time.
 */
async function readGap(input: {
  client: EvertraceApiClient;
  list: EvertraceList;
  gap: EvertraceGap;
  pages: number;
}): Promise<{ entries: EvertraceListEntry[]; gap?: EvertraceGap }> {
  const { gap } = input;
  const unread = (entry: EvertraceListEntry): boolean =>
    entry.createdAt > gap.after && (entry.createdAt < gap.before || (entry.createdAt === gap.before && !gap.seenAtBefore.includes(entry.id)));
  const entries = new Map<string, EvertraceListEntry>();
  let page = Math.max(1, gap.page - 1);
  let highest = 0;
  let proved = false;
  // Only pages from the one that was next on count against the ceiling: the page
  // read to prove the start has to cost nothing, or a ceiling of one never moves on.
  for (let fresh = 0; fresh < input.pages; ) {
    const data = await readPage(input.client, input.list, page);
    if (page >= gap.page) fresh += 1;
    highest = Math.max(highest, page);
    for (const entry of data.filter(unread)) entries.set(entry.id, entry);
    proved ||= page === 1 || data.some((entry) => entry.createdAt >= gap.before);
    if (data.length < PAGE_SIZE || data.some((entry) => entry.createdAt <= gap.after)) return { entries: [...entries.values()] };
    page = proved ? highest + 1 : page - 1;
  }
  const taken = [...entries.values()];
  if (taken.length === 0) return { entries: taken, gap: { ...gap, page: proved ? highest + 1 : page + 1 } };
  const oldest = oldestOf(taken);
  const same = oldest.before === gap.before;
  return {
    entries: taken,
    gap: { ...gap, ...oldest, ...(same ? { seenAtBefore: [...gap.seenAtBefore, ...oldest.seenAtBefore] } : {}), page: proved ? highest + 1 : page + 1 },
  };
}

/** A list named by its id or by its exact name. */
function resolveList(lists: EvertraceList[], list: string): EvertraceList {
  const match =
    lists.find((l) => l.id === list) ??
    lists.find((l) => l.name.toLowerCase() === list.toLowerCase());
  if (!match) {
    throw new Error(
      `EvertracePollSource: no list called "${list}" in this Evertrace workspace ` +
        `(saw: ${lists.map((l) => l.name).join(', ') || 'none'}).`,
    );
  }
  return match;
}
