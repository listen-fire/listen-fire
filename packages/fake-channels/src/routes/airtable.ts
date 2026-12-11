import { Router } from 'express';
import { createHmac, randomBytes } from 'crypto';
import { z } from 'zod';
import type { EntityStore } from '../store';

const SVC = 'airtable';

/** A registered fake Airtable webhook. `changeTypes` / `recordChangeScope`
 *  mirror what `createWebhook` sends in `specification.options.filters`; they
 *  are what makes the credit-saving filter REAL in the loop — a change kind (or
 *  a table) the webhook didn't subscribe to is never queued into its payload
 *  feed, so a ping pulls nothing and no movement runs. */
interface FakeWebhook {
  id: string;
  baseId: string;
  notificationUrl: string;
  dataTypes: string[];
  changeTypes: string[];
  recordChangeScope?: string;
  macSecretBase64: string;
  expirationTime: string;
  /** `specification.options.includes` as sent: what each change carries
   *  beside its changed cells. */
  includes?: { includePreviousCellValues?: boolean; includeCellValuesInFieldIds?: 'all' | string[] };
  /** The specification as sent, listed back as Airtable lists it. */
  specification?: unknown;
}

const SEVEN_DAYS_MS = 7 * 24 * 60 * 60 * 1000;

function payloadFeedType(webhookId: string): string {
  return `payload:${webhookId}`;
}

/** Map an Airtable change kind back to the table-change bucket Listen-Fire's adapter
 *  reads (`createdRecordsById` / `changedRecordsById` / `destroyedRecordIds`). */
type ChangeType = 'add' | 'update' | 'remove';

/** One record change, as the fake's dev-loop doors take it: cell values by
 *  field NAME, and (for an update) the changed cells' previous values. */
interface RecordChange {
  changeType: ChangeType;
  tableId: string;
  recordId: string;
  fields: Record<string, unknown>;
  previous?: Record<string, unknown>;
}

function changeOf(body: unknown): RecordChange | undefined {
  const b = (body ?? {}) as Record<string, unknown>;
  const changeType = b.changeType as ChangeType | undefined;
  const tableId = b.tableId as string | undefined;
  const recordId = b.recordId as string | undefined;
  if (!changeType || !tableId || !recordId) return undefined;
  return {
    changeType,
    tableId,
    recordId,
    fields: (b.fields ?? {}) as Record<string, unknown>,
    ...(b.previous !== undefined ? { previous: b.previous as Record<string, unknown> } : {}),
  };
}

/** Queue `change` on the webhook's payload feed, as Airtable builds a payload
 *  (cell values keyed by field id; an update's previous values beside its
 *  current ones, and the row's other cells as `unchanged` when the webhook
 *  asked for them).
 *  A change kind or a table the webhook didn't subscribe to is dropped. */
function appendChange(store: EntityStore, baseId: string, wh: FakeWebhook, change: RecordChange): Record<string, unknown> & { appended: boolean } {
  // A webhook on the base's schema alone (`tableMetadata`) is told of no row.
  if (!wh.dataTypes.includes('tableData')) {
    return { appended: false, reason: 'data_type_not_subscribed', dataTypes: wh.dataTypes };
  }
  if (!wh.changeTypes.includes(change.changeType)) {
    return { appended: false, reason: 'change_type_not_subscribed', subscribedChangeTypes: wh.changeTypes };
  }
  if (wh.recordChangeScope && wh.recordChangeScope !== change.tableId) {
    return { appended: false, reason: 'table_out_of_scope', recordChangeScope: wh.recordChangeScope };
  }

  // Translate field NAMES → field ids via the seeded table metadata so the
  // payload keys cell values by id (as real Airtable does). Unknown names
  // fall through as-is (the adapter then leaves them id-keyed).
  const tableMeta = store.get(SVC, `table:${baseId}`, change.tableId)?.data as
    | { fields?: { id: string; name: string }[] }
    | undefined;
  const idByName = new Map<string, string>();
  for (const f of tableMeta?.fields ?? []) idByName.set(f.name, f.id);
  const byFieldId = (cells: Record<string, unknown>) =>
    Object.fromEntries(Object.entries(cells).map(([name, value]) => [idByName.get(name) ?? name, value]));
  const cellValuesByFieldId = byFieldId(change.fields);

  const tableChange: {
    createdRecordsById?: Record<string, unknown>;
    changedRecordsById?: Record<string, unknown>;
    destroyedRecordIds?: string[];
  } = {};
  // The row's other cells, as a webhook asking `includeCellValuesInFieldIds`
  // gets them: from the stored row (cells by name or by id), less the changed.
  const asked = wh.includes?.includeCellValuesInFieldIds;
  const row = store.get(SVC, `record:${baseId}:${change.tableId}`, change.recordId)?.data as { fields?: Record<string, unknown> } | undefined;
  const unchanged = Object.fromEntries(
    Object.entries(byFieldId(row?.fields ?? {})).filter(([id]) => !(id in cellValuesByFieldId) && (asked === 'all' || (asked ?? []).includes(id))),
  );
  if (change.changeType === 'add') {
    tableChange.createdRecordsById = { [change.recordId]: { cellValuesByFieldId } };
  } else if (change.changeType === 'update') {
    tableChange.changedRecordsById = {
      [change.recordId]: {
        current: { cellValuesByFieldId },
        ...(change.previous !== undefined ? { previous: { cellValuesByFieldId: byFieldId(change.previous) } } : {}),
        ...(asked !== undefined ? { unchanged: { cellValuesByFieldId: unchanged } } : {}),
      },
    };
  } else {
    tableChange.destroyedRecordIds = [change.recordId];
  }

  const payload = {
    timestamp: new Date().toISOString(),
    // Numbered per base, as Airtable numbers its transactions.
    baseTransactionNumber: Number(store.nextId(SVC, `txn:${baseId}`)),
    changedTablesById: { [change.tableId]: tableChange },
  };
  const seq = store.nextId(SVC, payloadFeedType(wh.id));
  store.create(SVC, payloadFeedType(wh.id), payload, seq);
  return { appended: true, seq: Number(seq), payload };
}

/** What a base's schema change says, as Airtable's payload says it: a
 *  table renamed, or one made. */
type TableChange = { renamed: { tableId: string; name: string; previous: string } } | { created: { tableId: string; name: string } };

/** Queue a table's metadata change on a webhook that takes the base's schema
 *  (`dataTypes: ['tableMetadata']`), as Airtable builds that payload. */
function appendTableChange(store: EntityStore, wh: FakeWebhook, change: TableChange): boolean {
  if (!wh.dataTypes.includes('tableMetadata')) return false;
  const said =
    'renamed' in change
      ? { changedTablesById: { [change.renamed.tableId]: { changedMetadata: { current: { name: change.renamed.name }, previous: { name: change.renamed.previous } } } } }
      : { createdTablesById: { [change.created.tableId]: { metadata: { name: change.created.name } } } };
  const payload = {
    timestamp: new Date().toISOString(),
    baseTransactionNumber: Number(store.nextId(SVC, `txn:${wh.baseId}`)),
    ...said,
  };
  store.create(SVC, payloadFeedType(wh.id), payload, store.nextId(SVC, payloadFeedType(wh.id)));
  return true;
}

/** Ping a webhook as Airtable does: `{ base, webhook, timestamp }`, signed
 *  `x-airtable-content-mac: hmac-sha256=<hex>` with its base64 MAC secret. */
async function ping(baseId: string, webhook: FakeWebhook): Promise<{ webhookId: string; targetUrl: string; status: number; body: string }> {
  const body = JSON.stringify({ base: { id: baseId }, webhook: { id: webhook.id }, timestamp: new Date().toISOString() });
  const mac = createHmac('sha256', Buffer.from(webhook.macSecretBase64, 'base64')).update(body).digest('hex');
  const answer = await fetch(webhook.notificationUrl, {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'x-airtable-content-mac': `hmac-sha256=${mac}` },
    body,
  });
  return { webhookId: webhook.id, targetUrl: webhook.notificationUrl, status: answer.status, body: await answer.text() };
}

/** How many webhooks one OAuth integration may make on one base
 *  (https://airtable.com/developers/web/api/create-a-webhook): below the
 *  base's own cap of 10, so it is the one that binds. */
const OAUTH_WEBHOOKS_PER_BASE = 2;

/**
 * The part of Airtable's formula language a module's record search sends:
 * `AND(…)` and `OR(…)` of `{Field} = "text"` and `RECORD_ID() = "rec…"`. A
 * field is matched by name, or by the id the table names it by, as a record
 * holds either. Any other formula (a fuzzy name search) answers every
 * record, as this fake did before it read any.
 */
function formulaHolds(formula: string, record: Record<string, unknown>, fieldIds: Map<string, string>): boolean {
  const text = formula.trim();
  const call = /^(AND|OR)\((.*)\)$/s.exec(text);
  if (call) {
    const parts = splitArguments(call[2]!);
    return call[1] === 'AND' ? parts.every((part) => formulaHolds(part, record, fieldIds)) : parts.some((part) => formulaHolds(part, record, fieldIds));
  }
  const id = /^RECORD_ID\(\)\s*=\s*"((?:[^"\\]|\\.)*)"$/s.exec(text);
  if (id) return record.id === unescape(id[1]!);
  const field = /^\{([^}]+)\}\s*=\s*"((?:[^"\\]|\\.)*)"$/s.exec(text);
  if (field) {
    const name = field[1]!;
    const fields: Record<string, unknown> = typeof record.fields === 'object' && record.fields !== null ? { ...record.fields } : {};
    const held = fields[name] ?? fields[fieldIds.get(name) ?? name];
    return String(held ?? '') === unescape(field[2]!);
  }
  return true;
}

function unescape(text: string): string {
  return text.replace(/\\(.)/g, '$1');
}

/** A call's arguments, split at its top-level commas. */
function splitArguments(text: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let quoted = false;
  let start = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (quoted) {
      if (c === '\\') i++;
      else if (c === '"') quoted = false;
    } else if (c === '"') quoted = true;
    else if (c === '(') depth++;
    else if (c === ')') depth--;
    else if (c === ',' && depth === 0) {
      parts.push(text.slice(start, i));
      start = i + 1;
    }
  }
  parts.push(text.slice(start));
  return parts;
}

export function airtableRoutes(store: EntityStore): Router {
  const r = Router();
  // The fake's clock, moved on by `/control/advance-clock`.
  let clockAheadMs = 0;
  const now = () => Date.now() + clockAheadMs;
  const lapsed = (webhook: FakeWebhook) => Date.parse(webhook.expirationTime) <= now();

  // List bases
  r.get('/v0/meta/bases', (_req, res) => {
    const bases = store.list(SVC, 'base');
    res.json({ bases: bases.map((b) => b.data) });
  });

  // List tables for a base
  r.get('/v0/meta/bases/:baseId/tables', (req, res) => {
    const tables = store.list(SVC, `table:${req.params.baseId}`);
    res.json({ tables: tables.map((t) => t.data) });
  });

  // ── Webhook management (notify-then-pull source triggers) ─────────────────
  // The fake mirror of Airtable's per-base webhook API. The adapter's
  // `ensureEventSubscription` → `createWebhook` lands here; the inbound ping it
  // fires later makes `preprocessInbound` PULL from the payload feed below.

  // Register a webhook. Returns `macSecretBase64` ONCE (as real Airtable does) —
  // the listen reconciler persists it as the inbound HMAC key.
  r.post('/v0/bases/:baseId/webhooks', (req, res) => {
    const { baseId } = req.params;
    // Every caller is taken as one OAuth integration, as listen-fire's module
    // connects. A lapsed webhook is not counted: Airtable's docs do not say
    // whether one is.
    const live = store
      .list(SVC, 'webhook')
      .map((w) => w.data as unknown as FakeWebhook)
      .filter((w) => w.baseId === baseId && !lapsed(w));
    if (live.length >= OAUTH_WEBHOOKS_PER_BASE) {
      return res.status(422).json({
        error: {
          type: 'TOO_MANY_WEBHOOKS_BY_OAUTH_INTEGRATION_IN_BASE',
          message: `A single OAuth integration can create up to ${OAUTH_WEBHOOKS_PER_BASE} webhooks per base; base ${baseId} has ${live.length}`,
        },
      });
    }
    const filters = (req.body?.specification?.options?.filters ?? {}) as {
      dataTypes?: string[];
      changeTypes?: string[];
      recordChangeScope?: string;
    };
    const includes = (req.body?.specification?.options?.includes ?? {}) as FakeWebhook['includes'];
    const id = `ach${store.nextId(SVC, 'webhook')}`;
    const webhook: FakeWebhook = {
      id,
      baseId,
      notificationUrl: req.body?.notificationUrl ?? '',
      dataTypes: filters.dataTypes ?? ['tableData'],
      changeTypes: filters.changeTypes ?? ['add', 'update', 'remove'],
      ...(filters.recordChangeScope ? { recordChangeScope: filters.recordChangeScope } : {}),
      macSecretBase64: randomBytes(32).toString('base64'),
      expirationTime: new Date(now() + SEVEN_DAYS_MS).toISOString(),
      includes,
      specification: req.body?.specification ?? {},
    };
    store.create(SVC, 'webhook', { ...webhook }, id);
    res.json({
      id: webhook.id,
      macSecretBase64: webhook.macSecretBase64,
      expirationTime: webhook.expirationTime,
    });
  });

  // List a base's webhooks, each with the specification it was created with.
  r.get('/v0/bases/:baseId/webhooks', (req, res) => {
    const webhooks = store
      .list(SVC, 'webhook')
      .map((w) => w.data as unknown as FakeWebhook)
      .filter((w) => w.baseId === req.params.baseId)
      .map((w) => ({ id: w.id, notificationUrl: w.notificationUrl, expirationTime: w.expirationTime, specification: w.specification ?? {} }));
    res.json({ webhooks });
  });

  // Delete a webhook + drain its payload feed.
  r.delete('/v0/bases/:baseId/webhooks/:id', (req, res) => {
    const { id } = req.params;
    store.delete(SVC, 'webhook', id);
    for (const p of store.list(SVC, payloadFeedType(id))) {
      store.delete(SVC, payloadFeedType(id), p.id);
    }
    res.json({ ok: true });
  });

  // Extend a webhook's 7-day life. Driven by the refresh worker. A lapsed
  // webhook cannot be refreshed: it has to be registered anew.
  r.post('/v0/bases/:baseId/webhooks/:id/refresh', (req, res) => {
    const { id } = req.params;
    const existing = store.get(SVC, 'webhook', id);
    if (!existing) return res.status(404).json({ error: 'Webhook not found' });
    if (lapsed(existing.data as unknown as FakeWebhook)) {
      return res.status(404).json({ error: { type: 'NOT_FOUND', message: 'The webhook has expired' } });
    }
    const expirationTime = new Date(now() + SEVEN_DAYS_MS).toISOString();
    store.update(SVC, 'webhook', id, { ...existing.data, expirationTime });
    res.json({ expirationTime });
  });

  // Drain a webhook's payload feed from `cursor` (1-indexed; defaults to 1).
  // One page returns everything from the cursor on — `mightHaveMore` stays
  // false (the loop in `preprocessInbound` breaks). The returned `cursor` is
  // the resume point for the NEXT pull (max seq seen + 1).
  r.get('/v0/bases/:baseId/webhooks/:id/payloads', (req, res) => {
    const { id } = req.params;
    const cursor = req.query.cursor ? Number(req.query.cursor) : 1;
    const feed = store
      .list(SVC, payloadFeedType(id))
      .map((e) => ({ seq: Number(e.id), payload: e.data }))
      .sort((a, b) => a.seq - b.seq)
      .filter((e) => e.seq >= cursor);
    const nextCursor = feed.length > 0 ? feed[feed.length - 1].seq + 1 : cursor;
    res.json({
      payloads: feed.map((e) => e.payload),
      cursor: nextCursor,
      mightHaveMore: false,
    });
  });

  // Dev-loop seed hook (NOT a real Airtable route): append a single record
  // change to a webhook's payload feed. `dev:inject airtable-webhook` posts a
  // simplified `{ changeType, tableId, recordId, fields, previous? }` here; the
  // fake builds the real `changedTablesById` payload (keying cell values by
  // FIELD ID, mapped from the seeded table metadata — so `preprocessInbound`'s
  // id→name pass is exercised) and HONORS the webhook's subscription: a change
  // kind or a table the webhook didn't register for is dropped, never queued —
  // modeling Airtable's "we only ping for what you subscribed to" credit
  // guarantee.
  r.post('/v0/bases/:baseId/webhooks/:id/payloads', (req, res) => {
    const { baseId, id } = req.params;
    const webhook = store.get(SVC, 'webhook', id);
    if (!webhook) return res.status(404).json({ error: 'Webhook not found' });
    const change = changeOf(req.body);
    if (change === undefined) return res.status(400).json({ error: 'Expected { changeType, tableId, recordId, fields?, previous? }' });
    res.json(appendChange(store, baseId, webhook.data as unknown as FakeWebhook, change));
  });

  // What Airtable does when a record changes: queue the change on every
  // webhook of the base whose subscription takes it, then ping each one's
  // notification URL with `{ base, webhook, timestamp }`, signed as Airtable
  // signs (`x-airtable-content-mac: hmac-sha256=<hex>`, keyed by the webhook's
  // base64 MAC secret). The receiver then pulls the payload feed. Each ping's
  // answer comes back.
  //   POST /airtable/control/deliver { baseId, changeType, tableId, recordId, fields?, previous? }
  r.post('/control/deliver', async (req, res) => {
    const baseId = String(req.body?.baseId ?? '');
    const change = changeOf(req.body);
    if (baseId === '' || change === undefined) {
      return res.status(400).json({ error: 'Expected { baseId, changeType, tableId, recordId, fields?, previous? }' });
    }
    const deliveries: Array<{ webhookId: string; targetUrl: string; status: number; body: string }> = [];
    for (const { data } of store.list(SVC, 'webhook')) {
      const webhook = data as unknown as FakeWebhook;
      // A lapsed webhook is pinged no more.
      if (lapsed(webhook)) continue;
      if (webhook.baseId !== baseId || !appendChange(store, baseId, webhook, change).appended) continue;
      deliveries.push(await ping(baseId, webhook));
    }
    res.json({ deliveries });
  });

  // What Airtable does when a table is renamed: the table's metadata takes
  // the new name (the meta API lists it so), and every webhook of the base
  // that takes its schema (`tableMetadata`) is told, then pinged. Each
  // ping's answer comes back.
  //   POST /airtable/control/rename-table { baseId, tableId, name }
  r.post('/control/rename-table', async (req, res) => {
    const baseId = String(req.body?.baseId ?? '');
    const tableId = String(req.body?.tableId ?? '');
    const name = String(req.body?.name ?? '');
    const table = store.get(SVC, `table:${baseId}`, tableId);
    if (!table || name === '') return res.status(400).json({ error: 'Expected { baseId, tableId, name } naming a seeded table' });
    const previous = String((table.data as { name?: unknown }).name ?? '');
    store.update(SVC, `table:${baseId}`, tableId, { ...table.data, name });
    res.json({ deliveries: await tellSchemaWebhooks(baseId, { renamed: { tableId, name, previous } }) });
  });

  // What Airtable does when a table is made: the meta API lists it, and every
  // webhook of the base that takes its schema is told, then pinged.
  //   POST /airtable/control/create-table { baseId, table: { id, name, primaryFieldId?, fields? } }
  r.post('/control/create-table', async (req, res) => {
    const baseId = String(req.body?.baseId ?? '');
    const table = req.body?.table as { id?: unknown; name?: unknown } | undefined;
    if (!store.get(SVC, 'base', baseId) || typeof table?.id !== 'string' || typeof table.name !== 'string') {
      return res.status(400).json({ error: 'Expected { baseId, table: { id, name, … } } naming a seeded base' });
    }
    store.create(SVC, `table:${baseId}`, { fields: [], ...table }, table.id);
    res.json({ deliveries: await tellSchemaWebhooks(baseId, { created: { tableId: table.id, name: table.name } }) });
  });

  // What Airtable does when a base is renamed: the meta API lists it so, and
  // no webhook is told (Airtable reports no base made or renamed).
  //   POST /airtable/control/rename-base { baseId, name }
  r.post('/control/rename-base', (req, res) => {
    const baseId = String(req.body?.baseId ?? '');
    const name = String(req.body?.name ?? '');
    const base = store.get(SVC, 'base', baseId);
    if (!base || name === '') return res.status(400).json({ error: 'Expected { baseId, name } naming a seeded base' });
    store.update(SVC, 'base', baseId, { ...base.data, name });
    res.json({ ok: true });
  });

  /** Queue `change` on every live schema webhook of the base and ping each:
   *  each ping's answer. */
  async function tellSchemaWebhooks(baseId: string, change: TableChange): Promise<Array<{ webhookId: string; targetUrl: string; status: number; body: string }>> {
    const deliveries: Array<{ webhookId: string; targetUrl: string; status: number; body: string }> = [];
    for (const { data } of store.list(SVC, 'webhook')) {
      const webhook = data as unknown as FakeWebhook;
      if (lapsed(webhook) || webhook.baseId !== baseId || !appendTableChange(store, webhook, change)) continue;
      deliveries.push(await ping(baseId, webhook));
    }
    return deliveries;
  }

  // Move the fake's clock on (NOT a real Airtable route): a webhook lapses
  // once the clock passes its `expirationTime`, so a test can let a quiet
  // webhook age without waiting 7 days.
  //   POST /airtable/control/advance-clock { ms }
  r.post('/control/advance-clock', (req, res) => {
    const ms = Number(req.body?.ms);
    if (!Number.isFinite(ms) || ms < 0) return res.status(400).json({ error: 'Expected { ms }, a non-negative number' });
    clockAheadMs += ms;
    res.json({ now: new Date(now()).toISOString() });
  });

  // Airtable holds a cell by its field and answers it by the field's name,
  // whichever of the two a write named it by. A row kept under the name a
  // write happened to use read back as absent under the other: a `?:` on a
  // row the module had written by id saw an empty field and overwrote it.
  const byFieldName = (baseId: string, tableId: string, cells: Record<string, unknown>) => {
    const table = store.get(SVC, `table:${baseId}`, tableId)?.data as { fields?: { id: string; name: string }[] } | undefined;
    const nameById = new Map((table?.fields ?? []).map((f) => [f.id, f.name]));
    return Object.fromEntries(Object.entries(cells).map(([key, value]) => [nameById.get(key) ?? key, value]));
  };

  // Airtable refuses a select value that is none of the field's choices
  // unless `typecast` is set (then it makes the choice): a 422, applying none
  // of the write.
  const selectFieldsParser = z.object({
    fields: z.array(z.object({ id: z.string(), name: z.string(), type: z.string().optional(), options: z.object({ choices: z.array(z.object({ name: z.string() })).optional() }).optional() })),
  });
  const unknownChoice = (baseId: string, tableId: string, body: { fields?: Record<string, unknown>; typecast?: unknown }): string | undefined => {
    if (body.typecast === true) return undefined;
    const table = selectFieldsParser.safeParse(store.get(SVC, `table:${baseId}`, tableId)?.data);
    if (!table.success) return undefined;
    for (const [key, value] of Object.entries(body.fields ?? {})) {
      const field = table.data.fields.find((f) => f.id === key || f.name === key);
      const choices = field?.options?.choices;
      if ((field?.type !== 'singleSelect' && field?.type !== 'multipleSelects') || choices === undefined) continue;
      const names = new Set(choices.map((c) => c.name));
      const missing = (Array.isArray(value) ? value : [value]).find((v): v is string => typeof v === 'string' && !names.has(v));
      if (missing !== undefined) return missing;
    }
    return undefined;
  };
  const refuseUnknownChoice = (choice: string) => ({ error: { type: 'INVALID_MULTIPLE_CHOICE_OPTIONS', message: `Insufficient permissions to create new select option ""${choice}""` } });

  // Create record
  r.post('/v0/:baseId/:tableId', (req, res) => {
    const unknown = unknownChoice(req.params.baseId, req.params.tableId, req.body ?? {});
    if (unknown !== undefined) return res.status(422).json(refuseUnknownChoice(unknown));
    const id = `rec${store.nextId(SVC, `record:${req.params.baseId}:${req.params.tableId}`)}`;
    store.create(
      SVC,
      `record:${req.params.baseId}:${req.params.tableId}`,
      {
        id,
        fields: byFieldName(req.params.baseId, req.params.tableId, req.body.fields || {}),
        createdTime: new Date().toISOString(),
      },
      id,
    );
    res.json({ id });
  });

  // Update record
  r.patch('/v0/:baseId/:tableId/:recordId', (req, res) => {
    const key = `record:${req.params.baseId}:${req.params.tableId}`;
    const record = store.get(SVC, key, req.params.recordId);
    if (!record) return res.status(404).json({ error: 'Not found' });
    const { baseId, tableId } = req.params;
    const unknown = unknownChoice(baseId, tableId, req.body ?? {});
    if (unknown !== undefined) return res.status(422).json(refuseUnknownChoice(unknown));
    const fields = { ...byFieldName(baseId, tableId, record.data.fields as Record<string, unknown>), ...byFieldName(baseId, tableId, req.body.fields || {}) };
    store.update(SVC, key, req.params.recordId, { ...record.data, fields });
    res.json({ id: req.params.recordId, fields });
  });

  // Read one record
  r.get('/v0/:baseId/:tableId/:recordId', (req, res) => {
    const record = store.get(SVC, `record:${req.params.baseId}:${req.params.tableId}`, req.params.recordId);
    if (!record) return res.status(404).json({ error: { type: 'MODEL_ID_NOT_FOUND', message: 'Could not find a record with that id' } });
    res.json(record.data);
  });

  // Delete one record
  r.delete('/v0/:baseId/:tableId/:recordId', (req, res) => {
    const key = `record:${req.params.baseId}:${req.params.tableId}`;
    if (!store.get(SVC, key, req.params.recordId)) return res.status(404).json({ error: 'Not found' });
    store.delete(SVC, key, req.params.recordId);
    res.json({ id: req.params.recordId, deleted: true });
  });

  // List records
  r.get('/v0/:baseId/:tableId', (req, res) => {
    const key = `record:${req.params.baseId}:${req.params.tableId}`;
    const formula = typeof req.query.filterByFormula === 'string' ? req.query.filterByFormula : undefined;
    const table = store.get(SVC, `table:${req.params.baseId}`, req.params.tableId);
    const fieldIds = new Map(((table?.data.fields ?? []) as Array<{ id: string; name: string }>).map((f) => [f.name, f.id]));
    const records = store.list(SVC, key).filter((record) => formula === undefined || formulaHolds(formula, record.data, fieldIds));
    // Handle offset-based pagination
    const offset = req.query.offset ? Number(req.query.offset) : 0;
    const pageSize = 100;
    const page = records.slice(offset, offset + pageSize);
    const nextOffset = offset + pageSize < records.length ? String(offset + pageSize) : undefined;
    res.json({
      records: page.map((r) => r.data),
      offset: nextOffset,
    });
  });

  return r;
}
