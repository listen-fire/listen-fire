// Evertrace's poll (adapter protocol 2.6): Evertrace has no webhooks, so the
// host polls each listenable edge once for every listen sharing a connection
// and a taken filter. `Signals` is each signal created since the cursor;
// `List Entries` is each signal added to a list since it. Each edge keeps its
// own cursor: `Signals` the newest `createdAt` delivered, `List Entries` each
// list's own place (`EvertraceListPlace`).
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
import {
  EvertraceApiError,
  type EvertraceApiClient,
  type EvertraceList,
  type EvertraceListEntry,
  type EvertraceSignal,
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
  type EvertraceListPlace,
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

/** One list's place as a poll works with it (`EvertraceListPlace`). */
interface Place {
  after: number;
  seen: ReadonlySet<string>;
  from?: number;
}

function unreadable(what: string): Error {
  return new Error(`@lf/evertrace: the List Entries checkpoint holds ${what} that this version cannot read; the poll stops rather than guess what was delivered`);
}

/**
 * Each list's place, from a checkpoint of this version or an earlier one. The
 * version before kept a shared mark (`createdAfter`), which every list starts
 * at here. The round before also kept `gaps`, stretches of a list still to be
 * read: such a list starts at its oldest stretch's lower end, so what it had
 * delivered above that arrives again rather than anything being lost.
 */
function placesOf(cursor: unknown): Map<string, Place> {
  const places = new Map<string, Place>();
  if (typeof cursor !== 'object' || cursor === null) return places;
  const lists: unknown = Reflect.get(cursor, 'lists');
  if (lists !== undefined) {
    if (typeof lists !== 'object' || lists === null || Array.isArray(lists)) throw unreadable('a "lists" that is not an object');
    for (const [listId, value] of Object.entries(lists)) {
      if (typeof value !== 'object' || value === null) throw unreadable(`a place for list ${listId} that is not an object`);
      const after: unknown = Reflect.get(value, 'after');
      const seen: unknown = Reflect.get(value, 'seen') ?? [];
      const from: unknown = Reflect.get(value, 'from');
      if (typeof after !== 'number' || !Number.isFinite(after)) throw unreadable(`a place for list ${listId} with no time`);
      if (!Array.isArray(seen) || !seen.every((id) => typeof id === 'string')) throw unreadable(`a place for list ${listId} whose ids are not texts`);
      if (from !== undefined && !(typeof from === 'number' && Number.isSafeInteger(from) && from >= 0)) throw unreadable(`a place for list ${listId} with an unreadable "from"`);
      places.set(listId, { after, seen: new Set(seen), ...(typeof from === 'number' ? { from } : {}) });
    }
  }
  const gaps: unknown = Reflect.get(cursor, 'gaps');
  if (gaps !== undefined) {
    if (!Array.isArray(gaps)) throw unreadable('"gaps" that are not a list');
    for (const gap of gaps) {
      const listId: unknown = typeof gap === 'object' && gap !== null ? Reflect.get(gap, 'listId') : undefined;
      const after: unknown = typeof gap === 'object' && gap !== null ? Reflect.get(gap, 'after') : undefined;
      if (typeof listId !== 'string' || typeof after !== 'number' || !Number.isFinite(after)) throw unreadable('a gap');
      const known = places.get(listId);
      if (known === undefined || after < known.after) places.set(listId, { after, seen: new Set() });
    }
  }
  return places;
}

/** The place as the checkpoint keeps it; undefined when it says no more than the listen's own start. */
function keptPlace(place: Place, start: number): EvertraceListPlace | undefined {
  if (place.after === start && place.seen.size === 0 && place.from === undefined) return undefined;
  return { after: place.after, ...(place.seen.size > 0 ? { seen: [...place.seen] } : {}), ...(place.from !== undefined ? { from: place.from } : {}) };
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
  if (input.edge === EVERTRACE_SIGNALS_COLLECTION) {
    const read = await signalArrivals({ client, since, taken, log: options.log });
    return { arrivals: oldestFirst(read.arrivals), cursor: { createdAfter: read.newest } satisfies EvertraceCheckpoint };
  }
  const read = await entryArrivals({
    client, since, taken, places: placesOf(input.cursor), pages: (options.settings ?? EVERTRACE_DEFAULT_SETTINGS).listPages, log: options.log,
  });
  const lists = Object.fromEntries(
    [...read.places].flatMap(([listId, place]) => {
      const kept = keptPlace(place, since);
      return kept === undefined ? [] : [[listId, kept] as const];
    }),
  );
  return { arrivals: oldestFirst(read.arrivals), cursor: { createdAfter: since, ...(Object.keys(lists).length > 0 ? { lists } : {}) } satisfies EvertraceCheckpoint };
}

/** Oldest first — a run processes what Evertrace found in the order it found it. */
function oldestFirst(arrivals: Arrival[]): Arrival[] {
  return arrivals.sort((a, b) => (a.occurredAt ?? '').localeCompare(b.occurredAt ?? ''));
}

interface Read {
  arrivals: Arrival[];
  /** The newest `createdAt` seen, delivered or not, so none is read again. */
  newest: number;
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
  places: ReadonlyMap<string, Place>;
  pages: number;
  log: ModuleLog;
}): Promise<{ arrivals: Arrival[]; places: Map<string, Place> }> {
  const { named: lists, rest } = split(input.taken ?? [], [EVERTRACE_LIST_NAME_FIELD, EVERTRACE_LIST_NAME_FIELD_ID]);
  const { entries, places } = await entriesSinceCreation({ client: input.client, start: input.since, lists, places: input.places, pages: input.pages, log: input.log });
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
  return { arrivals, places };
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
 * each list in scope is read for what its place says is still to be
 * delivered. No list named covers every list the workspace has.
 *
 * A list's place is kept apart from every other list's, so a list missing
 * from one answer of `/lists` keeps its place. When the listen names no list,
 * such a list is asked for by its id: it is read if it is there, and its place
 * is dropped only when Evertrace answers that it is not found. A request that
 * fails fails the poll, and the checkpoint the engine holds stays as it was.
 */
async function entriesSinceCreation(input: {
  client: EvertraceApiClient;
  start: number;
  lists: readonly string[];
  places: ReadonlyMap<string, Place>;
  pages: number;
  log: ModuleLog;
}): Promise<{ entries: Array<{ entry: EvertraceListEntry; list: EvertraceList }>; places: Map<string, Place> }> {
  const all = await input.client.listLists();
  const scope = input.lists.length > 0 ? [...new Set(input.lists.map((named) => resolveList(all, named)))] : [...all];
  const places = new Map(input.places);
  if (input.lists.length === 0) {
    for (const listId of input.places.keys()) {
      if (all.some((list) => list.id === listId)) continue;
      let list: EvertraceList | undefined;
      try {
        list = await input.client.getList(listId);
      } catch (error) {
        if (error instanceof EvertraceApiError && error.status === 404) list = undefined;
        else if (refusal(error) !== undefined) {
          reportRefused({ log: input.log, list: listId, error });
          continue;
        } else throw error;
      }
      if (list !== undefined) {
        scope.push(list);
        continue;
      }
      // Dropping a place can only bring entries back again: a list seen again starts at the listen's own start, below it.
      input.log.info(`[evertrace] list ${listId} is gone (Evertrace answers not found); its place in the checkpoint is dropped`);
      places.delete(listId);
    }
  }

  const taken = new Map<string, { entry: EvertraceListEntry; list: EvertraceList }>();
  for (const list of scope) {
    const read = await readList({
      client: input.client, list, place: input.places.get(list.id) ?? { after: input.start, seen: new Set() }, pages: input.pages, log: input.log,
    }).catch((error: unknown) => {
      if (refusal(error) === undefined) throw error;
      reportRefused({ log: input.log, list: `"${list.name}" (${list.id})`, error });
      return undefined;
    });
    if (read === undefined) continue;
    for (const entry of read.entries) taken.set(entryKey(entry), { entry, list });
    places.set(list.id, read.place);
  }
  return { entries: [...taken.values()], places };
}

/** Evertrace refusing one list for a reason that stays until someone changes it (a 403 after access was removed). Not found, a bad key, a rate limit and server errors are not. */
function refusal(error: unknown): EvertraceApiError | undefined {
  if (!(error instanceof EvertraceApiError)) return undefined;
  const { status } = error;
  return status >= 400 && status < 500 && status !== 401 && status !== 404 && status !== 408 && status !== 429 ? error : undefined;
}

/**
 * A poll answers or fails as a whole, so a refused list cannot fail alone: the
 * other lists are delivered and the refused one keeps its place. The line is
 * written at every poll while the refusal lasts.
 */
function reportRefused(input: { log: ModuleLog; list: string; error: unknown }): void {
  const status = input.error instanceof EvertraceApiError ? input.error.status : 'an error';
  input.log.error(
    `[evertrace] list ${input.list} was refused by Evertrace (${status}) and was not read; its place is kept as it was and the other lists were read. ` +
      `Restore access to it or remove it from the listen to stop this line.`,
  );
}

const entryKey = (entry: EvertraceListEntry): string => encodeListEntryId({ listId: entry.listId, entryId: entry.id });

/** Requests one poll may spend per list finding where its unread entries begin. */
const FIND_REQUESTS = 40;
/** The most ids of one creation millisecond a place keeps. */
const SEEN_MOST = 1000;

async function readPage(client: EvertraceApiClient, list: EvertraceList, request: { page: number; limit: number; order: 'asc' | 'desc' }): Promise<EvertraceListEntry[]> {
  const { data } = await client.listListEntries(list.id, { page: request.page, limit: request.limit, sortBy: 'entry_created_at', sortOrder: request.order });
  return data;
}

/** The page of `PAGE_SIZE` entries that holds `offset`. Evertrace pages by number, so only whole pages are asked for. */
function pageAt(offset: number): { page: number; start: number } {
  const start = offset - (offset % PAGE_SIZE);
  return { page: start / PAGE_SIZE + 1, start };
}

/** A page of a list read oldest first that is already known to lie at or before the place. */
interface Settled {
  start: number;
  length: number;
  lastId: string;
}

/**
 * Whether the page just before the one read next still ends with the entry it
 * ended with. No entry was removed from before it in between, so the next page
 * starts where this one ended and nothing slipped between them.
 */
async function stillEndsWith(client: EvertraceApiClient, list: EvertraceList, settled: Settled): Promise<boolean> {
  const again = await readPage(client, list, { page: pageAt(settled.start).page, limit: PAGE_SIZE, order: 'asc' });
  return again.length === settled.length && again.at(-1)?.id === settled.lastId;
}

/**
 * The place after `read`, one answer: everything it holds is delivered, so the
 * place moves to its newest time, and the ids read at that time are the ones
 * delivered there. An answer only older than the place leaves it as it is.
 */
function advanced(place: Place, read: readonly EvertraceListEntry[], options: { list: EvertraceList; log: ModuleLog }): Place {
  if (read.length === 0) return place;
  const newest = Math.max(...read.map((entry) => entry.createdAt));
  if (newest < place.after) return place;
  const atNewest = read.filter((entry) => entry.createdAt === newest).map((entry) => entry.id);
  const seen = new Set(newest === place.after ? [...place.seen, ...atNewest] : atNewest);
  if (seen.size <= SEEN_MOST) return { after: newest, seen };
  // A failing poll would fail again at the same place for good. Reading is oldest first, so the newest ids are the ones the next read meets again.
  options.log.warn(
    `[evertrace] list "${options.list.name}" (${options.list.id}): more than ${SEEN_MOST} entries made in the same millisecond (${new Date(newest).toISOString()}); ` +
      `the checkpoint keeps the newest ${SEEN_MOST} ids, so an entry whose id was dropped can arrive a second time`,
  );
  return { after: newest, seen: new Set([...seen].slice(-SEEN_MOST)) };
}

/**
 * One list, from its place. The newest page usually holds everything new:
 * when it holds an entry made strictly before the place, or it is the whole
 * list, it holds every entry still to be delivered, as one answer can.
 * Otherwise the list is behind, and is read oldest first (`readBehind`).
 */
async function readList(input: {
  client: EvertraceApiClient;
  list: EvertraceList;
  place: Place;
  pages: number;
  log: ModuleLog;
}): Promise<{ entries: EvertraceListEntry[]; place: Place }> {
  const { place } = input;
  const newest = await readPage(input.client, input.list, { page: 1, limit: PAGE_SIZE, order: 'desc' });
  if (newest.length < PAGE_SIZE || newest.some((entry) => entry.createdAt < place.after)) {
    const fresh = newest.filter((entry) => unreadAt(place, entry));
    const settled = { after: place.after, seen: place.seen };
    return { entries: fresh, place: fresh.length === 0 ? settled : advanced(settled, newest, { list: input.list, log: input.log }) };
  }
  return readBehind(input);
}

const unreadAt = (place: Place, entry: EvertraceListEntry): boolean =>
  entry.createdAt > place.after || (entry.createdAt === place.after && !place.seen.has(entry.id));

/**
 * A list with more to deliver than its newest page holds, read oldest first
 * from its place, so what it still owes is always one piece: everything after
 * the place. Only whole pages of `PAGE_SIZE` are asked for, and each is judged
 * by what it holds. A page counts when it shows where it stands: it starts the
 * list, or it holds an entry made strictly before the place, or it directly
 * follows a page already known to lie at or before the place and asking for
 * that page again still ends with the same entry (`stillEndsWith`). Such a page
 * is one answer, so it holds every entry between its oldest and its newest,
 * and whatever was added or removed between two requests cannot hide one. A
 * page that does not count was asked for too far on (entries below were
 * removed), and the read steps back; one that lies wholly before the place
 * jumps on. Page numbers only aim the requests.
 *
 * More entries in one creation millisecond than a page holds cannot be passed
 * that way. Inside them, a page also counts when its first entry is one already
 * delivered at the place's time: that relies on Evertrace answering entries of
 * one time in the same order on every request, which has not been tried.
 */
async function readBehind(input: {
  client: EvertraceApiClient;
  list: EvertraceList;
  place: Place;
  pages: number;
  log: ModuleLog;
}): Promise<{ entries: EvertraceListEntry[]; place: Place }> {
  const { list } = input;
  let place: Place = { after: input.place.after, seen: input.place.seen };
  const delivered = new Map<string, EvertraceListEntry>();
  let offset = input.place.from ?? Math.max(0, (list.entriesCount ?? 0) - PAGE_SIZE);
  let before: number | undefined;
  let beyond: number | undefined;
  let back = PAGE_SIZE;
  let settled: Settled | undefined;
  let pages = 0;
  for (let finds = 0; pages < input.pages && finds < FIND_REQUESTS; ) {
    const request = pageAt(offset);
    const read = await readPage(input.client, list, { page: request.page, limit: PAGE_SIZE, order: 'asc' });
    let counts = request.start === 0 || read.some((entry) => entry.createdAt < place.after) || place.seen.has(read[0]?.id ?? '');
    if (!counts && read.length > 0 && settled !== undefined && request.start === settled.start + settled.length) {
      counts = await stillEndsWith(input.client, list, settled);
      if (!counts) settled = undefined;
    }
    if (!counts || read.length === 0) {
      if (request.start === 0) return { entries: [...delivered.values()], place };
      finds += 1;
      beyond = request.start;
      // Entries removed meanwhile can leave what an earlier page said out of date.
      if (before !== undefined && before >= beyond) before = undefined;
      offset = before !== undefined ? between(before, beyond) : Math.max(0, request.start - back);
      back *= 2;
      continue;
    }
    const last = read[read.length - 1];
    if (last === undefined) throw new Error('@lf/evertrace: a page that counts holds an entry');
    settled = { start: request.start, length: read.length, lastId: last.id };
    if (read.length === PAGE_SIZE && Math.max(...read.map((entry) => entry.createdAt)) < place.after) {
      finds += 1;
      before = request.start + read.length;
      if (beyond !== undefined && beyond < before) beyond = undefined;
      offset = beyond !== undefined ? between(before, beyond) : before * 2;
      continue;
    }
    const held = delivered.size;
    for (const entry of read) if (unreadAt(place, entry)) delivered.set(entry.id, entry);
    place = advanced(place, read, { list, log: input.log });
    // A first page that delivers nothing only finds the place again; it must not use up the poll's pages.
    if (delivered.size > held || pages > 0) pages += 1;
    else finds += 1;
    if (read.length < PAGE_SIZE) return { entries: [...delivered.values()], place };
    offset = request.start + read.length;
    before = undefined;
    beyond = undefined;
    back = PAGE_SIZE;
  }
  if (delivered.size === 0) {
    throw new Error(
      `@lf/evertrace: the poll of list "${list.name}" (${list.id}) delivered none of the entries still to come: ` +
        `they lie past what list_pages (${input.pages}) pages read, or the list changed faster than they could be found. ` +
        `Nothing was skipped, and the checkpoint stays where it was. Raise the setting list_pages.`,
    );
  }
  input.log.warn(`[evertrace] list "${list.name}" (${list.id}): ${delivered.size} entries delivered, more remain for the next poll (list_pages ${input.pages})`);
  // The next poll starts at the last page read, which counts again by what it holds.
  return { entries: [...delivered.values()], place: { ...place, from: settled?.start ?? Math.max(0, offset) } };
}

/**
 * Where to ask next when a page ending at `before` lay wholly before the place
 * and one starting at `beyond` lay wholly after it: the page halfway, which at
 * the end is the page that directly follows the one before.
 */
function between(before: number, beyond: number): number {
  return before + PAGE_SIZE * Math.floor((beyond - before) / (2 * PAGE_SIZE));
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
