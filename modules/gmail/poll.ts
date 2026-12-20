// Gmail's poll of its two listenable edges (adapter protocol 2.6): the
// host polls an edge once for every listen sharing a connection and a taken
// filter. `Messages` is each message added to the mailbox since the mark;
// `Labelings` each label added to a message already in it.
//
// Push was available and deliberately not taken: a Pub/Sub topic, a public push
// endpoint and a watch that must be renewed every week are a lot of moving parts
// to buy a minute of latency nobody needs.
//
// The marker is PERISHABLE — Gmail can drop it after a week, sometimes sooner —
// so the cursor carries a second mark, the last seen time, and an expired
// marker resyncs from that rather than leaving the listen dead forever.
//
// History is exact but Gmail's SEARCH, which applies the listen's `Query`,
// only catches up eventually. An arrival the search does not admit yet rides
// the cursor as pending and is re-checked on later polls, so a slow index
// delays a message rather than losing it.
//
// The module applies the whole taken filter itself — `Query` and labels
// upstream, the rest over what it fetched — so every arrival says
// `takenApplied`, and a label named as a person sees it (`"Deals"`) matches
// the label id the message carries.

import type { ModuleKv, ModuleLog, PollEdgeAnswer, PollEdgeInput } from 'module-kit/define';
import { holds, takenComparisons, type TakenComparison } from 'module-kit/taken';
import type { GmailClientSource } from './adapter';

import {
  GmailApiError,
  type GmailApiClient,
  type GmailLabel,
  type GmailHistoryAddition,
  type GmailHistoryType,
  type GmailLabelAddition,
  type GmailMessage,
  type GmailMessageRef,
} from './api_client';
import { LabelNames, isSystemLabel } from './label_names';
import { decodeGmailMessage, type GmailMessageRecord } from './mime';
import { combineGmailQueries } from './filter';
import { GMAIL_DEFAULT_SETTINGS, type GmailSettings } from './settings';
import { labelingLandingFields, messageLandingFields } from './schema';
import {
  GMAIL_LABELINGS_COLLECTION,
  GMAIL_LABELING_DISPLAY_NAME,
  GMAIL_MESSAGES_COLLECTION,
  GMAIL_MESSAGE_DISPLAY_NAME,
  GMAIL_QUERY_FIELD,
  type GmailCheckpoint,
  type GmailPendingArrival,
  type GmailRecheck,
} from './types';

/** An arrival that landed (the gone kind is never a poll's). */
type Arrival = Extract<PollEdgeAnswer['arrivals'][number], { landing: unknown }>;

/** Gmail's search leaves these out unless the request asks for them. */
const SPAM_AND_TRASH = new Set(['SPAM', 'TRASH']);

/** How many changes one poll will deliver. A poll that meets more than this
 *  advances the mark only over what it took, so the rest arrives on the next
 *  poll rather than being lost. */
const MAX_PER_TICK = 100;

/** How far back a resync reaches when the cursor carries no last seen time
 *  — which can only happen to a row written before both marks existed. */
const RESYNC_FALLBACK_MS = 24 * 60 * 60 * 1000;

const LABEL_FIELD = 'Label';
const LABEL_TYPE_FIELD = 'Label Type';
const LABELS_FIELD = 'Labels';

function checkpointOf(value: unknown): GmailCheckpoint {
  if (typeof value !== 'object' || value === null) return {};
  const historyId = Reflect.get(value, 'historyId');
  const lastSeenAt = Reflect.get(value, 'lastSeenAt');
  const pending = pendingOf(Reflect.get(value, 'pending'));
  const recheck = recheckOf(Reflect.get(value, 'recheck'));
  return {
    ...(typeof historyId === 'string' && historyId !== '' ? { historyId } : {}),
    ...(typeof lastSeenAt === 'string' && lastSeenAt !== '' ? { lastSeenAt } : {}),
    ...(pending.length > 0 ? { pending } : {}),
    ...(recheck !== undefined ? { recheck } : {}),
  };
}

/** A cursor written before `recheck` existed has none. A `seen` that does not
 *  parse is read as nothing seen: what that costs is a repeat. */
function recheckOf(value: unknown): GmailRecheck | undefined {
  if (typeof value !== 'object' || value === null) return undefined;
  const after = Reflect.get(value, 'after');
  const before = Reflect.get(value, 'before');
  const seen = Reflect.get(value, 'seen');
  if (!Number.isSafeInteger(after) || !Number.isSafeInteger(before) || typeof after !== 'number' || typeof before !== 'number') return undefined;
  return { after, before, seen: Array.isArray(seen) ? seen.filter((id): id is string => typeof id === 'string' && id !== '') : [] };
}

/** The most ids of the stretch a cursor keeps as already seen (about 20 KB).
 *  One past it is fetched again by the next search of the stretch, and its
 *  repeat is dropped by the message's id: a second fetch, never a loss. */
const RECHECK_SEEN_MOST = 1000;

function seenOf(ids: readonly string[]): string[] {
  return [...new Set(ids)].slice(0, RECHECK_SEEN_MOST);
}

/** Two stretches to search again, as one that covers both. */
function joinRecheck(a: GmailRecheck | undefined, b: GmailRecheck): GmailRecheck {
  if (a === undefined) return b;
  return { after: Math.min(a.after, b.after), before: Math.max(a.before, b.before), seen: seenOf([...a.seen, ...b.seen]) };
}

/** A cursor written before `pending` existed has none; an entry that does
 *  not parse is dropped rather than failing the listen. */
function pendingOf(value: unknown): GmailPendingArrival[] {
  if (!Array.isArray(value)) return [];
  const out: GmailPendingArrival[] = [];
  for (const entry of value) {
    if (typeof entry !== 'object' || entry === null) continue;
    const id = Reflect.get(entry, 'id');
    const firstSeenAt = Reflect.get(entry, 'firstSeenAt');
    if (typeof id !== 'string' || id === '') continue;
    if (typeof firstSeenAt !== 'string' || Number.isNaN(Date.parse(firstSeenAt))) continue;
    out.push({ id, firstSeenAt });
  }
  return out;
}

/**
 * The labels a listen names, as ids (what history and a message carry) and
 * names (what Gmail's search takes). A system label is its own id and name; a
 * user label may be written either way, and is looked up once per poll. One
 * the mailbox does not have fails the poll, naming the labels it does have.
 */
async function resolveLabels(client: GmailApiClient, names: LabelNames, written: readonly string[]): Promise<GmailLabel[]> {
  if (written.every(isSystemLabel)) return written.map((id) => ({ id, name: id }));
  const known = await names.list();
  return written.map((label) => {
    if (isSystemLabel(label)) return { id: label, name: label };
    const found =
      known.find((k) => k.id === label) ??
      known.find((k) => k.name === label) ??
      known.find((k) => k.name.toLowerCase() === label.toLowerCase());
    if (found === undefined) {
      const theirs = known.filter((k) => !isSystemLabel(k.id)).map((k) => k.name);
      throw new Error(
        `a Gmail listen names the label '${label}', which ${client.credentials.mailbox} does not have — ` +
          `its labels are ${theirs.length > 0 ? theirs.join(', ') : 'none of its own'} (or a system label such as INBOX)`,
      );
    }
    return found;
  });
}

/** The listened edge, by name. */
type ListenedEdge = typeof GMAIL_MESSAGES_COLLECTION | typeof GMAIL_LABELINGS_COLLECTION;

function listenedEdge(edge: string): ListenedEdge {
  if (edge === GMAIL_MESSAGES_COLLECTION || edge === GMAIL_LABELINGS_COLLECTION) return edge;
  throw new Error(`@lf/gmail: no edge ${edge} to poll (its listenable edges are ${GMAIL_MESSAGES_COLLECTION} and ${GMAIL_LABELINGS_COLLECTION})`);
}

/**
 * What one poll of an edge reads, from the filter the listens sharing it
 * take: Gmail's search (`Query`), the labels it reads history by (a
 * message's `Labels CONTAINS`, every one held; a labeling's `Label`, any one
 * named), and the rest, judged over what it fetched.
 */
interface Watch {
  edge: ListenedEdge;
  query?: string;
  labels?: string[];
  /** A message's ORs of `Labels CONTAINS` (`containsAny`): one of each held. */
  anyLabels?: string[][];
  rest: TakenComparison[];
  /** False when the filter has a part this cannot read: the host judges it all. */
  applied: boolean;
}

export function watchOf(edge: string, filter: unknown): Watch {
  const listened = listenedEdge(edge);
  const taken = takenComparisons(filter);
  if (taken === undefined) return { edge: listened, rest: [], applied: false };
  const queries: string[] = [];
  const labels: string[] = [];
  const anyLabels: string[][] = [];
  let labelling: string[] | undefined;
  const rest: TakenComparison[] = [];
  for (const comparison of taken) {
    const { field, op, value } = comparison;
    if (field === GMAIL_QUERY_FIELD && op === 'eq' && typeof value === 'string') {
      queries.push(value.trim());
    } else if (listened === GMAIL_MESSAGES_COLLECTION && field === LABELS_FIELD && op === 'contains' && typeof value === 'string') {
      labels.push(value.trim());
    } else if (listened === GMAIL_MESSAGES_COLLECTION && field === LABELS_FIELD && op === 'containsAny' && Array.isArray(value)) {
      anyLabels.push([...new Set(value.map((label) => String(label).trim()))]);
    } else if (listened === GMAIL_LABELINGS_COLLECTION && field === LABEL_FIELD && labelling === undefined && (op === 'eq' || op === 'in')) {
      labelling = (Array.isArray(value) ? value : [value]).map(String);
    } else {
      rest.push(comparison);
    }
  }
  const query = combineGmailQueries(...queries);
  const named = listened === GMAIL_MESSAGES_COLLECTION ? labels : labelling;
  return {
    edge: listened,
    ...(query !== undefined ? { query } : {}),
    ...(named !== undefined && named.length > 0 ? { labels: [...new Set(named)] } : {}),
    ...(anyLabels.length > 0 ? { anyLabels } : {}),
    rest,
    applied: true,
  };
}

/**
 * What one poll reads of history. A message listen naming labels it must
 * hold reads the history of the first (every arrival must carry them all);
 * one naming none, or only labels of which it must hold one, reads the whole
 * mailbox. A labeling listen reads each label it names, or the whole mailbox
 * for any label.
 */
interface WatchPlan {
  reads: { labelId?: string; types: GmailHistoryType[] }[];
  /** Whether an added label counts. */
  counts: (label: string) => boolean;
  /** The search terms that narrow by the labels (each Gmail's AND). */
  labelTerms: string[];
  includeSpamTrash: boolean;
}

function watchPlan(edge: ListenedEdge, named: GmailLabel[] | undefined, anyOf: GmailLabel[][] = []): WatchPlan {
  const term = (label: GmailLabel) => `label:${/[\s():]/.test(label.name) ? `"${label.name}"` : label.name}`;
  // Gmail's braces are an OR of the terms inside them.
  const terms = [...(named ?? []).map(term), ...anyOf.map((group) => (group.length === 1 ? term(group[0]) : `{${group.map(term).join(' ')}}`))];
  const spamOrTrash = (named === undefined && anyOf.length === 0) || [...(named ?? []), ...anyOf.flat()].some((label) => SPAM_AND_TRASH.has(label.id));
  if (edge === GMAIL_MESSAGES_COLLECTION) {
    const first = named?.[0];
    return {
      reads: [{ ...(first !== undefined ? { labelId: first.id } : {}), types: ['messageAdded'] }],
      counts: () => false,
      labelTerms: terms,
      includeSpamTrash: spamOrTrash,
    };
  }
  if (named === undefined) return { reads: [{ types: ['labelAdded'] }], counts: () => true, labelTerms: [], includeSpamTrash: true };
  const ids = new Set(named.map((label) => label.id));
  return {
    reads: named.map((label) => ({ labelId: label.id, types: ['labelAdded'] })),
    counts: (label) => ids.has(label),
    labelTerms: [],
    includeSpamTrash: true,
  };
}

/** Gmail's `after:` takes whole epoch SECONDS, and is inclusive — so a resync
 *  asks from the last seen second and the host drops what it already
 *  delivered. */
function afterTerm(sinceMs: number): string {
  return `after:${Math.floor(sinceMs / 1000)}`;
}

function searchOf(plan: WatchPlan, terms: (string | undefined)[]): { query: string; includeSpamTrash?: true } {
  const query = combineGmailQueries(...plan.labelTerms, ...terms) ?? '';
  return plan.includeSpamTrash ? { query, includeSpamTrash: true } : { query };
}

/** Whether every taken comparison the poll did not apply upstream holds of a
 *  landing's fields. */
function holdsAll(fields: Record<string, unknown>, rest: readonly TakenComparison[]): boolean {
  return rest.every((comparison) => holds(fields[comparison.field], comparison));
}

/** Where a poll says what it decided about a message no run will show. */
/** What a failing search of a resync says: the host keeps the cursor it handed over. */
const UNMOVED = `The poll's checkpoint did not move, so the next poll starts from the same place.`;

const SILENT: ModuleLog = { debug: () => undefined, info: () => undefined, warn: () => undefined, error: () => undefined };

/** One poll's messages by id, each fetched at most once (null: deleted). */
class Fetched {
  private readonly held = new Map<string, Promise<GmailMessage | null>>();
  constructor(private readonly client: GmailApiClient) {}

  raw(id: string): Promise<GmailMessage | null> {
    let message = this.held.get(id);
    if (message === undefined) {
      message = messageOrGone(this.client, id);
      this.held.set(id, message);
    }
    return message;
  }

  async record(id: string): Promise<GmailMessageRecord | null> {
    const message = await this.raw(id);
    return message === null ? null : decodeGmailMessage(message);
  }
}

/** What the end of the grace decides about a message the query did not admit yet. */
type Decision = { deliver: true; why: 'admitted' | 'undecided' } | { deliver: false; why: 'excluded' | 'gone' };

/** One mailbox's poll, over the client its host's credential reaches it with. */
export class GmailPollSource {
  private readonly settings: GmailSettings;
  private readonly log: ModuleLog;
  private readonly kv: ModuleKv | undefined;

  constructor(
    private readonly client: GmailClientSource,
    options: { settings?: GmailSettings; log?: ModuleLog; kv?: ModuleKv } = {},
  ) {
    this.settings = options.settings ?? GMAIL_DEFAULT_SETTINGS;
    this.log = options.log ?? SILENT;
    this.kv = options.kv;
  }

  async poll(input: PollEdgeInput): Promise<PollEdgeAnswer> {
    const watch = watchOf(input.edge, input.filter);
    const client = await this.client();
    const names = new LabelNames(client);
    const named = watch.labels === undefined ? undefined : await resolveLabels(client, names, watch.labels);
    const anyOf: GmailLabel[][] = [];
    for (const group of watch.anyLabels ?? []) anyOf.push(await resolveLabels(client, names, group));
    const plan = watchPlan(watch.edge, named, anyOf);

    const now = Date.now();
    const mark = checkpointOf(input.cursor);

    // First poll: take the mailbox's current marker and deliver nothing. A
    // live listen hears from go-live onward — it never backfills the mailbox
    // (which would flood the run on connect). Past mail stays reachable
    // through the root's `Messages` collection.
    if (mark.historyId === undefined) {
      const profile = await client.getProfile();
      return { arrivals: [], cursor: { historyId: profile.historyId, lastSeenAt: new Date(now).toISOString() } };
    }

    const messages = watch.edge === GMAIL_MESSAGES_COLLECTION;
    const fetch = new Fetched(client);
    const taken = await this.changes({ client, historyId: mark.historyId, lastSeenAt: mark.lastSeenAt, plan, messages, query: watch.query, now });

    // The stretch around a resync is searched again (`recheck`); a resync in
    // this very poll has just searched it.
    let recheck = taken.recheck !== undefined ? joinRecheck(mark.recheck, taken.recheck) : mark.recheck;
    let found = taken.found;
    if (messages && recheck !== undefined && taken.recheck === undefined) {
      const searched = await this.searchAgain({ client, plan, query: watch.query, recheck, now, filter: input.filter });
      if (searched.listed !== undefined) {
        const seen = new Set(recheck.seen);
        found = [...found, ...searched.listed.filter((ref) => !seen.has(ref.id))];
      }
      recheck = searched.recheck;
    }

    let arrivals: Arrival[];
    let pending: GmailPendingArrival[] = [];
    if (messages) {
      // Arrivals carried over from earlier polls go through the same
      // narrowing as this poll's: one the search now admits arrives now.
      const fresh = new Set([...taken.refs, ...found].map((ref) => ref.id));
      const carried = (mark.pending ?? []).filter((entry) => !fresh.has(entry.id));
      const candidates = [...taken.refs, ...carried.map((entry) => ({ id: entry.id }))];
      const { fetched, unadmitted, notFound } = await this.fetchMessages({ client, fetch, refs: candidates, found, plan, query: watch.query });
      const firstSeen = new Map(carried.map((entry) => [entry.id, entry.firstSeenAt]));
      // A "not found" may pass (a message asked for the moment it was
      // announced): the id is asked for again on later polls, and given up
      // only at the end of the grace, saying so.
      for (const id of notFound) {
        const firstSeenAt = firstSeen.get(id) ?? new Date(now).toISOString();
        const waited = Math.round((now - Date.parse(firstSeenAt)) / 1000);
        if (waited < this.settings.pendingGraceSeconds) {
          pending.push({ id, firstSeenAt });
          continue;
        }
        this.log.warn(`[gmail] message ${id}: Gmail has answered "not found" for it since ${firstSeenAt} (${waited} seconds, pending_grace_seconds ${this.settings.pendingGraceSeconds}), so it is taken as deleted and is not delivered`);
      }
      for (const id of unadmitted) {
        const firstSeenAt = firstSeen.get(id) ?? new Date(now).toISOString();
        const waited = Math.round((now - Date.parse(firstSeenAt)) / 1000);
        if (waited < this.settings.pendingGraceSeconds) {
          pending.push({ id, firstSeenAt });
          continue;
        }
        // `unadmitted` is only ever non-empty under a query.
        const decision = await this.decide({ client, fetch, plan, query: watch.query ?? '', id, waited });
        if (decision.deliver) {
          const message = await fetch.record(id);
          if (message !== null) fetched.push(message);
        }
      }
      if (taken.recheck !== undefined && recheck !== undefined) {
        // What the resync fetched inside the stretch is already seen; outside
        // it, keeping the id would only grow the checkpoint.
        const from = recheck.after * 1000;
        const inStretch = fetched.filter((message) => message.date === null || Date.parse(message.date) >= from).map((message) => message.id);
        recheck = { ...recheck, seen: seenOf([...recheck.seen, ...inStretch]) };
      }
      const held = new Set((named ?? []).map((label) => label.id));
      // Held by id, as history and the message carry them; delivered by name.
      const holding = fetched
        .filter((message) => [...held].every((id) => message.labels.includes(id)))
        .filter((message) => anyOf.every((group) => group.some((label) => message.labels.includes(label.id))))
        // Oldest first — a run handles the mail in the order it arrived.
        .sort((a, b) => (a.date ?? '').localeCompare(b.date ?? ''));
      arrivals = (await names.named(holding))
        .map((message) => messageArrival(message, watch))
        .filter((arrival) => holdsAll(arrival.landing.fields, watch.rest));
    } else {
      arrivals = await this.labelArrivals({ client, fetch, names, labelled: taken.labelled, watch });
    }

    // `lastSeenAt` is the moment this poll LOOKED, not the newest message's own
    // date: a resync from it asks Gmail for everything since the last look,
    // which is the question the missing marker left unanswered. It moves only
    // when the poll took everything: past a poll that stopped short it would
    // pass the messages left for the next poll, which a resync would then
    // never ask for. Anything the overlap re-delivers is dropped by its identity.
    const lastSeenAt = taken.complete ? new Date(now).toISOString() : mark.lastSeenAt;
    const cursor: GmailCheckpoint = {
      historyId: taken.historyId ?? mark.historyId,
      ...(lastSeenAt !== undefined ? { lastSeenAt } : {}),
      ...(pending.length > 0 ? { pending } : {}),
      ...(recheck !== undefined ? { recheck } : {}),
    };
    // The stretch's last search is due at its end, sooner than the interval may come.
    if (recheck !== undefined) return { arrivals, cursor, pollAgainAt: new Date(recheck.before * 1000).toISOString() };
    return { arrivals, cursor };
  }

  /**
   * What has arrived, and which watched labels were added, since the mark.
   *
   * The normal path is Gmail's own history, which is cheap and exact. When
   * Gmail has DROPPED the marker (the 404 it gives once the marker is too old)
   * arrivals come from a search from the last seen time instead.
   * Label additions have no such search (a message's labels say what it
   * carries, not when each was added), so a resync delivers NONE: the
   * additions in the lost stretch are skipped, never replayed as new, and the
   * mark restarts from the mailbox's current one.
   */
  private async changes(input: {
    client: GmailApiClient;
    historyId: string;
    lastSeenAt: string | undefined;
    plan: WatchPlan;
    messages: boolean;
    query: string | undefined;
    now: number;
  }): Promise<TakenChanges> {
    const { client, plan } = input;
    try {
      const reads: LabelHistory[] = [];
      for (const read of plan.reads) {
        reads.push(await readLabelHistory({ client, startHistoryId: input.historyId, ...read }));
      }
      return takeChanges(reads, { arrivals: input.messages, counts: plan.counts });
    } catch (error) {
      if (!(error instanceof GmailApiError) || error.failure !== 'history_expired') throw error;
    }

    // The marker is read BEFORE the search: whatever Gmail records after it
    // comes from history on the next poll, so the search need only reach it.
    const profile = await client.getProfile();
    if (!input.messages) return { refs: [], found: [], labelled: [], historyId: profile.historyId, complete: true };
    const resyncedAt = Date.now();
    const overlap = this.settings.resyncOverlapSeconds;
    const sinceMs = input.lastSeenAt ? Date.parse(input.lastSeenAt) : NaN;
    // Back by the overlap too: the host's clock and Google's need not agree.
    const since = (Number.isNaN(sinceMs) ? input.now - RESYNC_FALLBACK_MS : sinceMs) - overlap * 1000;
    const messages = await this.readSearch({
      client,
      search: searchOf(plan, [afterTerm(since), input.query]),
      what: `the messages since ${new Date(since).toISOString()} after Gmail dropped its change marker`,
      then: UNMOVED,
    });
    // A message that arrived just before the marker was read may not be in
    // the search's index yet: the stretch around now is searched again.
    const at = Math.floor(resyncedAt / 1000);
    return {
      refs: [],
      found: dedupe(messages),
      labelled: [],
      historyId: profile.historyId,
      complete: true,
      recheck: { after: at - overlap, before: at + overlap, seen: [] },
    };
  }

  /**
   * The second search of the stretch around a resync. It never holds back
   * what history named: while the stretch is open a failing search is written
   * to the host's log by name, the stretch is kept as it was, and the next
   * poll searches it again. When the last search, due at the stretch's end,
   * fails too, that poll fails by name saying the stretch was never read a
   * second time, and the poll after it goes on without the stretch. A poll
   * that fails keeps the cursor it was handed, so what says it has already
   * failed once lives in the module's own store.
   */
  private async searchAgain(input: {
    client: GmailApiClient;
    plan: WatchPlan;
    query: string | undefined;
    recheck: GmailRecheck;
    now: number;
    filter: unknown;
  }): Promise<{ listed?: GmailMessageRef[]; recheck: GmailRecheck | undefined }> {
    const { recheck, now } = input;
    const stretch = `the messages from ${new Date(recheck.after * 1000).toISOString()} to ${new Date(recheck.before * 1000).toISOString()}`;
    const ended = now >= recheck.before * 1000;
    const reported = `gmail:stretch-not-read-again:${recheck.after}:${recheck.before}:${JSON.stringify(input.filter ?? null)}`;
    if (ended && this.kv !== undefined && (await this.kv.get(reported)) !== undefined) {
      await this.kv.delete(reported);
      this.log.warn(`[gmail] ${stretch} were never read a second time (the poll before this one failed saying so); the listen goes on without them`);
      return { recheck: undefined };
    }
    let listed: GmailMessageRef[];
    try {
      listed = await this.readSearch({
        client: input.client,
        search: searchOf(input.plan, [`after:${recheck.after}`, `before:${recheck.before}`, input.query]),
        what: `${stretch}, searched again after Gmail dropped its change marker`,
        then: '',
      });
    } catch (error) {
      const reason = error instanceof Error ? error.message : String(error);
      if (!ended) {
        this.log.warn(`[gmail] the search of ${stretch} again failed; the messages Gmail's history names are delivered, and the next poll searches the stretch again. ${reason}`);
        return { recheck };
      }
      const failure = `@lf/gmail: ${stretch}, around the moment Gmail dropped its change marker, were never read a second time: the last search of them failed. A message in them that Gmail's search did not show yet when the marker was dropped may have been missed. Raise the setting resync_pages (now ${this.settings.resyncPages}) if the search needs more pages. The next poll goes on without this stretch. ${reason}`;
      if (this.kv === undefined) {
        this.log.error(`[gmail] ${failure}`);
        return { recheck: undefined };
      }
      await this.kv.set(reported, new Date(now).toISOString());
      throw new Error(failure, { cause: error });
    }
    return { listed, recheck: ended ? undefined : { ...recheck, seen: seenOf(listed.map((ref) => ref.id)) } };
  }

  /**
   * Every message of a search (a resync's, or the stretch searched again).
   *
   * A listing of more than one page is never trusted once: if Gmail's page
   * token is an offset, a message removed from an earlier page during the
   * listing shifts the rest up, and one message falls between two pages. The
   * removed message was listed by that pass and is missing from the next, so
   * the listing is read again until a pass holds every id of the pass before
   * (that earlier pass then had no removal on a page it had read, so it skipped
   * nothing). What every pass found is returned. A one page answer is one
   * response and is trusted as it is.
   *
   * The poll's checkpoint is only written from a poll that returns, so a
   * search that stops here (the pages run out, a token given twice, a failing
   * page) leaves the checkpoint where it was and the next poll searches from
   * the same place: nothing is skipped.
   */
  private async readSearch(input: { client: GmailApiClient; search: { query: string; includeSpamTrash?: true }; what: string; then: string }): Promise<GmailMessageRef[]> {
    const { resyncPages } = this.settings;
    const { what, then: unmoved } = input;
    const found = new Map<string, GmailMessageRef>();
    let before: Set<string> | undefined;
    let pages = 0;
    for (let passes = 1; ; passes += 1) {
      const pass: GmailMessageRef[] = [];
      let passPages = 0;
      let pageToken: string | undefined;
      for (;;) {
        if (pages >= resyncPages) {
          if (passes === 1) {
            throw new Error(`@lf/gmail: reading ${what} stopped after ${pages} pages (${pass.length} messages) with more still to read. Raise the setting resync_pages (now ${resyncPages}) to read more.${unmoved === '' ? '' : ` ${unmoved}`}`);
          }
          const whole = passes - 1;
          const disagreed = whole === 1 ? 'one whole reading, and the next could not be finished' : `${whole} whole readings, each missing a message the one before it listed, and the next could not be finished`;
          throw new Error(
            `@lf/gmail: reading ${what} read ${pages} pages before two readings agreed: ${disagreed}. A message removed while Gmail pages can make another fall between two pages, so a reading is trusted only when it holds every message of the one before. Raise the setting resync_pages (now ${resyncPages}) to read more; while messages keep being removed during the reading (a program archiving each message it is handed), more pages do not help.${unmoved === '' ? '' : ` ${unmoved}`}`,
          );
        }
        const result = await input.client.listMessages({ ...input.search, maxResults: MAX_PER_TICK, ...(pageToken !== undefined ? { pageToken } : {}) });
        pages += 1;
        passPages += 1;
        pass.push(...result.messages);
        if (result.nextPageToken === undefined) break;
        if (result.nextPageToken === pageToken) {
          throw new Error(`@lf/gmail: reading ${what} was given the same page token twice, after ${passPages} pages and ${pass.length} messages, so it cannot tell where the rest is.${unmoved === '' ? '' : ` ${unmoved}`}`);
        }
        pageToken = result.nextPageToken;
      }
      for (const ref of pass) if (!found.has(ref.id)) found.set(ref.id, ref);
      const ids = new Set(pass.map((ref) => ref.id));
      if (passPages === 1 || (before !== undefined && [...before].every((id) => ids.has(id)))) return [...found.values()];
      before = ids;
    }
  }

  /**
   * One arrival per counted label added to a message, narrowed by the
   * listen's query and the rest of its filter. The message existed before it
   * was labelled, so the search has long caught up on it: one the query does
   * not admit is excluded, not pending. A message deleted since it was
   * labelled is skipped.
   */
  private async labelArrivals(input: { client: GmailApiClient; fetch: Fetched; names: LabelNames; labelled: GmailLabelAddition[]; watch: Watch }): Promise<Arrival[]> {
    const { watch } = input;
    // What the addition alone says is judged before a message is fetched.
    const own = new Set([LABEL_FIELD, LABEL_TYPE_FIELD]);
    const additions: NamedAddition[] = [];
    for (const change of input.labelled) {
      const label = await input.names.nameOf(change.label);
      if (holdsAll({ [LABEL_FIELD]: label, [LABEL_TYPE_FIELD]: labelTypeOf(change.label) }, watch.rest.filter((c) => own.has(c.field)))) additions.push({ change, label });
    }
    if (additions.length === 0) return [];
    const plan: WatchPlan = { reads: [], counts: () => true, labelTerms: [], includeSpamTrash: true };
    const allowed = await this.narrow({ client: input.client, fetch: input.fetch, refs: additions.map(({ change }) => change), plan, query: watch.query });
    const arrivals: Arrival[] = [];
    for (const addition of additions) {
      const { change } = addition;
      if (!allowed.has(change.id)) continue;
      const message = await input.fetch.record(change.id);
      if (message === null) continue;
      const [named] = await input.names.named([message]);
      const arrival = labelingArrival(named ?? message, addition, watch);
      if (holdsAll(arrival.landing.fields, watch.rest)) arrivals.push(arrival);
    }
    return arrivals;
  }

  /**
   * The messages behind the refs, narrowed by the listen's search.
   *
   * History does not take a query, so a listen with one narrows HERE — a
   * search whose answer is intersected with the ids in hand, which is a page
   * or two of ids rather than a fetch per message that is then thrown away.
   * The ids the search did NOT admit come back too: the caller decides whether
   * the index has not caught up yet or the query excludes them.
   */
  private async fetchMessages(input: {
    client: GmailApiClient;
    fetch: Fetched;
    refs: GmailMessageRef[];
    /** Found by a search that carried the listen's query: admitted already. */
    found: GmailMessageRef[];
    plan: WatchPlan;
    query: string | undefined;
  }): Promise<{ fetched: GmailMessageRecord[]; unadmitted: string[]; notFound: string[] }> {
    const admitted = new Set(input.found.map((ref) => ref.id));
    const toNarrow = input.refs.filter((ref) => !admitted.has(ref.id));
    const allowed = toNarrow.length === 0 ? new Set<string>() : await this.narrow({ ...input, refs: toNarrow });
    const fetched: GmailMessageRecord[] = [];
    const unadmitted: string[] = [];
    const notFound: string[] = [];
    for (const ref of dedupe([...input.found, ...toNarrow])) {
      if (!admitted.has(ref.id) && !allowed.has(ref.id)) {
        unadmitted.push(ref.id);
        continue;
      }
      const message = await input.fetch.record(ref.id);
      if (message !== null) fetched.push(message);
      else notFound.push(ref.id);
    }
    return { fetched, unadmitted, notFound };
  }

  /**
   * The subset of ids the listen's own query admits. No query ⇒ all of them,
   * and no request — history was already read per label.
   *
   * The search is read newest first for `narrow_pages` pages. An id it did not
   * show is excluded only if the search was read to its end; when the pages ran
   * out first, the id may simply lie further down a broad search, so each such
   * id is asked about by its own Message-ID instead of being counted excluded.
   */
  private async narrow(input: { client: GmailApiClient; fetch: Fetched; refs: GmailMessageRef[]; plan: WatchPlan; query: string | undefined }): Promise<Set<string>> {
    const wanted = new Set(input.refs.map((ref) => ref.id));
    if (input.query === undefined) return wanted;
    const admitted = new Set<string>();
    let pageToken: string | undefined;
    for (let page = 0; page < this.settings.narrowPages; page += 1) {
      const result = await input.client.listMessages({
        ...searchOf(input.plan, [input.query]),
        maxResults: MAX_PER_TICK,
        ...(pageToken !== undefined ? { pageToken } : {}),
      });
      for (const message of result.messages) {
        if (wanted.has(message.id)) admitted.add(message.id);
      }
      pageToken = result.nextPageToken;
      if (pageToken === undefined || admitted.size === wanted.size) break;
    }
    if (pageToken === undefined || admitted.size === wanted.size) return admitted;
    for (const id of wanted) {
      if (admitted.has(id)) continue;
      if (await this.searchAdmits({ ...input, query: input.query, id })) admitted.add(id);
    }
    return admitted;
  }

  /**
   * Whether the listen's search admits one message, asked about by the
   * message's own Message-ID or, with none Gmail's search can take, by a
   * window of its own time. An answer that cannot be read whole admits
   * nothing: the id waits, and the end of its grace decides it.
   */
  private async searchAdmits(input: { client: GmailApiClient; fetch: Fetched; plan: WatchPlan; query: string; id: string }): Promise<boolean> {
    const message = await input.fetch.raw(input.id);
    // A message deleted since history saw it is in no search.
    if (message === null) return false;
    const own = ownTerms(message);
    if (own === undefined) return false;
    // Two messages can share a Message-ID (a copy sent to oneself, a list's
    // copy): the answer is read whole and matched on the message's own id.
    const found = await this.listIds({ client: input.client, search: searchOf(input.plan, [input.query, ...own]) });
    return found.complete && found.ids.has(input.id);
  }

  /**
   * The end of a pending message's grace. The index is asked first whether it
   * holds the message at all (its own terms, no query); only then does the
   * query's answer mean anything, since a search the index has not reached
   * yet admits nothing. A message the index does not show, or that cannot be
   * asked about, is DELIVERED: a run for a message the query might exclude is
   * visible, a message dropped is not. Each decision goes to the host's log.
   */
  private async decide(input: { client: GmailApiClient; fetch: Fetched; plan: WatchPlan; query: string; id: string; waited: number }): Promise<Decision> {
    const { id, waited } = input;
    const grace = `pending_grace_seconds ${this.settings.pendingGraceSeconds}`;
    const message = await input.fetch.raw(id);
    if (message === null) {
      this.log.info(`[gmail] message ${id} was deleted before the listen's query could be decided for it; it is not delivered`);
      return { deliver: false, why: 'gone' };
    }
    const own = ownTerms(message);
    if (own === undefined) {
      this.log.warn(`[gmail] message ${id} has neither a Message-ID nor a time Gmail's search can be asked about, so whether the listen's query admits it cannot be told after ${waited} seconds (${grace}); it is delivered, and a run may start for a message the query would exclude`);
      return { deliver: true, why: 'undecided' };
    }
    const indexed = await this.listIds({ client: input.client, search: { query: own.join(' '), includeSpamTrash: true } });
    if (!indexed.complete || !indexed.ids.has(id)) {
      this.log.warn(`[gmail] message ${id}: Gmail's search still does not show it ${waited} seconds after it arrived (${grace}), so whether the listen's query admits it cannot be told; it is delivered, and a run may start for a message the query would exclude`);
      return { deliver: true, why: 'undecided' };
    }
    const admitted = await this.listIds({ client: input.client, search: searchOf(input.plan, [input.query, ...own]) });
    if (!admitted.complete) {
      this.log.warn(`[gmail] message ${id}: the listen's search by the message's own terms has more than narrow_pages (${this.settings.narrowPages}) pages, so whether the query admits it cannot be told; it is delivered, and a run may start for a message the query would exclude`);
      return { deliver: true, why: 'undecided' };
    }
    if (admitted.ids.has(id)) {
      this.log.info(`[gmail] message ${id}: the listen's query admits it, ${waited} seconds after it arrived; it is delivered`);
      return { deliver: true, why: 'admitted' };
    }
    this.log.info(`[gmail] message ${id}: Gmail's search shows it and the listen's query excludes it; it is not delivered`);
    return { deliver: false, why: 'excluded' };
  }

  /**
   * The ids a small search answers (one message's own), page by page up to
   * `narrow_pages`. `complete` is false when pages were left unread or Gmail
   * gave a page token twice: the caller then decides nothing from it.
   */
  private async listIds(input: { client: GmailApiClient; search: { query: string; includeSpamTrash?: true } }): Promise<{ ids: Set<string>; complete: boolean }> {
    const ids = new Set<string>();
    let pageToken: string | undefined;
    for (let page = 0; page < this.settings.narrowPages; page += 1) {
      const result = await input.client.listMessages({ ...input.search, maxResults: MAX_PER_TICK, ...(pageToken !== undefined ? { pageToken } : {}) });
      for (const message of result.messages) ids.add(message.id);
      if (result.nextPageToken === undefined) return { ids, complete: true };
      if (result.nextPageToken === pageToken) break;
      pageToken = result.nextPageToken;
    }
    return { ids, complete: false };
  }
}

function labelTypeOf(label: string): 'system' | 'user' {
  return isSystemLabel(label) ? 'system' : 'user';
}

/** A message added to the mailbox, as it lands on `Messages`. It carries the
 *  search its poll made as its `Query`, so the host's own check agrees. */
function messageArrival(message: GmailMessageRecord, watch: Watch): Arrival {
  const record = { ...message, ...(watch.query !== undefined ? { query: watch.query } : {}) };
  return {
    edge: GMAIL_MESSAGES_COLLECTION,
    identity: message.id,
    landing: { recordId: message.id, recordType: GMAIL_MESSAGE_DISPLAY_NAME, fields: messageLandingFields(record) },
    ...(message.date !== null ? { occurredAt: message.date } : {}),
    ...(watch.applied ? { takenApplied: true } : {}),
  };
}

/** A label addition from history (which names the label by id), with the
 *  label's name. */
interface NamedAddition {
  change: GmailLabelAddition;
  label: string;
}

/** A label added to a message, as it lands on `Labelings`: its own, keyed by
 *  where in the mailbox's history it happened (by the label's id, which
 *  outlives a rename), so a label removed and added again is a second one;
 *  about its message. It carries the label by name. */
function labelingArrival(message: GmailMessageRecord, added: NamedAddition, watch: Watch): Arrival {
  const { change, label } = added;
  const id = `${message.id}:${change.label}:${change.historyId ?? ''}`;
  const record = {
    ...message,
    labelingId: id,
    label,
    labelType: labelTypeOf(change.label),
    ...(watch.query !== undefined ? { query: watch.query } : {}),
  };
  return {
    edge: GMAIL_LABELINGS_COLLECTION,
    identity: id,
    landing: { recordId: id, recordType: GMAIL_LABELING_DISPLAY_NAME, fields: labelingLandingFields(record) },
    about: { recordType: GMAIL_MESSAGE_DISPLAY_NAME, externalId: message.id },
    ...(watch.applied ? { takenApplied: true } : {}),
  };
}

/** One label's history since the mark, read page by page. */
interface LabelHistory {
  added: GmailHistoryAddition[];
  labelled: GmailLabelAddition[];
  /** The mailbox's marker as this read finished — only meaningful when it
   *  read to the end. */
  historyId?: string;
  /** False when the read stopped early at the tick's cap with pages left. */
  complete: boolean;
}

/**
 * Every page of one label's history, stopping once a tick's worth is in hand —
 * what lies past that stays in Gmail's history for the next tick, because the
 * mark only advances over what was taken.
 */
async function readLabelHistory(input: {
  client: GmailApiClient;
  startHistoryId: string;
  /** Absent: the whole mailbox. */
  labelId?: string;
  types: readonly GmailHistoryType[];
}): Promise<LabelHistory> {
  const added: GmailHistoryAddition[] = [];
  const labelled: GmailLabelAddition[] = [];
  let pageToken: string | undefined;
  for (;;) {
    const page = await input.client.listHistory({
      startHistoryId: input.startHistoryId,
      ...(input.labelId !== undefined ? { labelId: input.labelId } : {}),
      types: input.types,
      ...(pageToken !== undefined ? { pageToken } : {}),
    });
    added.push(...page.added);
    labelled.push(...page.labelled);
    pageToken = page.nextPageToken;
    if (pageToken === undefined) {
      return {
        added,
        labelled,
        ...(page.historyId !== undefined ? { historyId: page.historyId } : {}),
        complete: true,
      };
    }
    if (added.length + labelled.length >= MAX_PER_TICK) return { added, labelled, complete: false };
  }
}

/** A history id as a number to order by — Gmail's are decimal strings that
 *  outgrow a double. */
function historyOrder(id: string | undefined): bigint | undefined {
  return id !== undefined && /^\d+$/.test(id) ? BigInt(id) : undefined;
}

function minOrder(values: (bigint | undefined)[]): bigint | undefined {
  let min: bigint | undefined;
  for (const value of values) {
    if (value !== undefined && (min === undefined || value < min)) min = value;
  }
  return min;
}

/** One change history recorded: a message arriving, or a label being added
 *  to one. */
type HistoryChange =
  | { kind: 'arrived'; ref: GmailHistoryAddition }
  | { kind: 'labelled'; ref: GmailLabelAddition };

function changeKey(change: HistoryChange): string {
  switch (change.kind) {
    case 'arrived':
      return `arrived:${change.ref.id}`;
    case 'labelled':
      // The same record read off two labels' histories is one; the label
      // added again later is another.
      return `labelled:${change.ref.id}:${change.ref.label}:${change.ref.historyId ?? ''}`;
    default:
      return unreachable(change);
  }
}

function unreachable(value: never): never {
  throw new Error(`GmailPollSource: an unknown history change ${JSON.stringify(value)}`);
}

/** The newest history id a read holds, of any kind. */
function lastOrder(read: LabelHistory): bigint | undefined {
  let max: bigint | undefined;
  for (const ref of [...read.added, ...read.labelled]) {
    const at = historyOrder(ref.historyId);
    if (at !== undefined && (max === undefined || at > max)) max = at;
  }
  return max;
}

/**
 * The union of every label's changes the listen asked for, and the mark the
 * next tick reads from. A label addition counts only for a label the plan
 * counts: Gmail's label filter returns every change to a message CARRYING the
 * label, which includes other labels being added to it.
 *
 * When everything was read and taken, the mark is the mailbox's marker — the
 * LOWEST the reads reported, since a message landing on one label between two
 * labels' reads is only covered from the earlier one. When the tick stopped
 * short, the mark sits just before the first change it did not take, so the
 * next tick starts there; whatever it re-reads was already delivered and is
 * dropped by its identity.
 */
/** What one poll took, and whether that was everything there was to take. */
interface TakenChanges {
  /** From history: still to be narrowed by the listen's query. */
  refs: GmailMessageRef[];
  /** From a resync's search, which carried the query: admitted. */
  found: GmailMessageRef[];
  labelled: GmailLabelAddition[];
  historyId?: string;
  complete: boolean;
  /** Set by a resync: the stretch to search again. */
  recheck?: GmailRecheck;
}

function takeChanges(
  reads: LabelHistory[],
  wanted: { arrivals: boolean; counts: (label: string) => boolean },
): TakenChanges {
  const seen = new Set<string>();
  const all: HistoryChange[] = [];
  for (const read of reads) {
    const changes: HistoryChange[] = [
      ...(wanted.arrivals ? read.added : []).map((ref) => ({ kind: 'arrived' as const, ref })),
      ...read.labelled.filter((ref) => wanted.counts(ref.label)).map((ref) => ({ kind: 'labelled' as const, ref })),
    ];
    for (const change of changes) {
      const key = changeKey(change);
      if (seen.has(key)) continue;
      seen.add(key);
      all.push(change);
    }
  }
  const ordered = [...all].sort((a, b) => {
    const x = historyOrder(a.ref.historyId);
    const y = historyOrder(b.ref.historyId);
    if (x === undefined || y === undefined) return x === y ? 0 : x === undefined ? 1 : -1;
    return x < y ? -1 : x > y ? 1 : 0;
  });

  // An unfinished label vouches only for what it read — past its last
  // change, the other labels' changes are not yet comparable with its own.
  const frontier = minOrder(reads.filter((read) => !read.complete).map(lastOrder));
  const eligible =
    frontier === undefined
      ? ordered
      : ordered.filter((change) => {
          const at = historyOrder(change.ref.historyId);
          return at !== undefined && at <= frontier;
        });
  const taken = eligible.slice(0, MAX_PER_TICK);
  const refs: GmailMessageRef[] = [];
  const labelled: GmailLabelAddition[] = [];
  for (const change of taken) {
    switch (change.kind) {
      case 'arrived': {
        const { id, threadId } = change.ref;
        refs.push({ id, ...(threadId != null ? { threadId } : {}) });
        break;
      }
      case 'labelled':
        labelled.push(change.ref);
        break;
      default:
        unreachable(change);
    }
  }

  const everything = frontier === undefined && taken.length === ordered.length;
  if (everything) {
    const marker = minOrder(reads.map((read) => historyOrder(read.historyId)));
    return { refs, found: [], labelled, ...(marker !== undefined ? { historyId: String(marker) } : {}), complete: true };
  }
  const next = historyOrder(eligible[taken.length]?.ref.historyId);
  const resume = next !== undefined ? next - 1n : frontier;
  return { refs, found: [], labelled, ...(resume !== undefined ? { historyId: String(resume) } : {}), complete: false };
}

/**
 * Search terms that find one message: its Message-ID, or else the three
 * seconds around the moment Gmail received it (`after:` and `before:` take
 * whole seconds; a second either side holds it whether each end counts in or
 * out). Undefined when it has neither.
 */
function ownTerms(message: GmailMessage): string[] | undefined {
  const bare = decodeGmailMessage(message).rfcMessageId?.trim().replace(/^<|>$/g, '');
  if (bare !== undefined && bare !== '' && !/[\s"(){}]/.test(bare)) return [`rfc822msgid:${bare}`];
  const received = Number(message.internalDate ?? '');
  if (!Number.isFinite(received) || received <= 0) return undefined;
  const second = Math.floor(received / 1000);
  return [`after:${second - 1}`, `before:${second + 2}`];
}

/** A message by id, or null when it has been deleted since history saw it. */
async function messageOrGone(client: GmailApiClient, id: string): Promise<GmailMessage | null> {
  try {
    return await client.getMessage(id);
  } catch (error) {
    if (error instanceof GmailApiError && error.status === 404) return null;
    throw error;
  }
}

/** One event per message per tick. Gmail's history records a message once per
 *  CHANGE, so a message that arrived and was then labelled appears twice. */
function dedupe<T extends GmailMessageRef>(refs: T[]): T[] {
  const seen = new Set<string>();
  const out: T[] = [];
  for (const ref of refs) {
    if (seen.has(ref.id)) continue;
    seen.add(ref.id);
    out.push(ref);
  }
  return out;
}
