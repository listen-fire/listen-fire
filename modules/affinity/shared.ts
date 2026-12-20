// Affinity TG adapter — shared helpers used across the per-entity concept
// files: the whoami-derived web base URL (memoised per adapter instance), the
// `{ name, url }` display-data builders (lifted from the v3 output), the noop
// tracer the AffinityOperations layer expects, and the custom-field write path
// (a copy of the v3 `writeFieldValues`, which now refuses a value it cannot send).

import type { AffinityAPIClient } from './api_client';
import type { AffinityOperations } from './operations';
import type { ParentAssociation, ParentLink, WriteInput } from 'movement-engine/public/adapter';

import { z } from 'zod';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';
import { WRITE_MAY_HAVE_APPLIED_CODE, writeFailureUnder } from 'engine-contracts';

import { endsTheCall, valueType } from './api_client';
import { AffinityAmbiguousMatch } from './common';
import { logger } from 'movement-engine/public/log';
import { writeParentLinks } from 'engine-contracts/adapter';
import {
  decodedFixedType,
  isReferenceValueType,
  listScopedFieldDisplayNames,
  INTERACTION_TYPE_LABELS,
  INTERACTION_DIRECTION_LABELS,
  REMINDER_TYPE_LABELS,
  REMINDER_RESET_TYPE_LABELS,
  REMINDER_STATUS_LABELS,
  type AffinityFieldMeta,
} from './types';

// ── Web base URL (whoami subdomain) ──────────────────────────────────────────

export interface WebUrlSource {
  getWebBaseUrl(): Promise<string>;
}

export function makeWebBaseUrlResolver(client: AffinityAPIClient): WebUrlSource {
  let cached: string | null = null;
  return {
    async getWebBaseUrl(): Promise<string> {
      if (cached) return cached;
      try {
        const whoami = await client.getWhoami();
        cached = `https://${whoami.tenant.subdomain}.affinity.co`;
      } catch (err) {
        if (endsTheCall(err)) throw err;
        logger.warn('[AffinityAdapter] failed to fetch whoami for web URL — using default', { err });
        cached = 'https://app.affinity.co';
      }
      return cached;
    },
  };
}

// ── Display-data builders (lifted from output_v3/adapters/affinity.ts) ──────

export function buildOrgData(
  org: { id: number; name?: string | null; domain?: string | null; domains?: string[] | null },
  webBaseUrl: string,
): Record<string, unknown> {
  const data: Record<string, unknown> = {};
  if (org.name) data.name = org.name;
  if (org.domain) data.domain = org.domain;
  if (org.domains?.length) data.domains = org.domains;
  data.url = `${webBaseUrl}/companies/${org.id}`;
  return data;
}

export function buildPersonData(
  person: {
    id: number;
    first_name?: string | null;
    last_name?: string | null;
    primary_email?: string | null;
    emails?: string[] | null;
  },
  webBaseUrl: string,
): Record<string, unknown> {
  const data: Record<string, unknown> = {};
  if (person.first_name || person.last_name) {
    data.name = [person.first_name, person.last_name].filter(Boolean).join(' ');
  }
  if (person.primary_email) data.email = person.primary_email;
  if (person.emails?.length) data.emails = person.emails;
  data.url = `${webBaseUrl}/persons/${person.id}`;
  return data;
}

// ── Canonical record data (keyed by descriptor fieldId) ─────────────────────
// A traversed record (org→people, person→orgs) is stamped on the position so a
// downstream read (`person.Email`) resolves. `getFieldValue` looks values up by
// the descriptor's INTERNAL fieldId (`email`, `firstName`, …), so the position
// data must use those keys — NOT the raw Affinity API keys (`primary_email`,
// `first_name`). This is the "the record exposes keys that match the write"
// rule: the canonical record speaks the same field ids the writer does.
// Custom-field values are NOT inline on the API record — they live behind
// `/field-values`. Only built-ins land here; the adapter's `getFieldValue`
// override fetches a position's custom values on demand (memoised per record),
// so both halves of a record read through one surface.

export function canonicalPersonData(person: {
  first_name?: string | null;
  last_name?: string | null;
  primary_email?: string | null;
  emails?: string[] | null;
}): Record<string, unknown> {
  return {
    firstName: person.first_name ?? null,
    lastName: person.last_name ?? null,
    name: [person.first_name, person.last_name].filter(Boolean).join(' ') || null,
    email: person.primary_email ?? null,
    emails: person.emails ?? null,
  };
}

export function canonicalOrgData(org: {
  name?: string | null;
  domain?: string | null;
  domains?: string[] | null;
}): Record<string, unknown> {
  return {
    name: org.name ?? null,
    domain: org.domain ?? null,
    domains: org.domains ?? null,
  };
}

// The read-surface landings (notes / files / opportunities / reminders /
// interactions / relationship strengths) follow the same rule: data keyed by
// the descriptor's fieldId so the BaseAdapter scalar read resolves, with the
// link ids (`*_ids` / embedded objects) riding along so the onward hops can
// route without a refetch. Wire enums (reminder type/status, interaction
// type/direction) land as their LABELS — the same vocabulary the descriptor's
// `enumValues` publishes, one namespace.

export function canonicalNoteData(note: {
  id: number;
  content?: string | null;
  created_at?: string | null;
  updated_at?: string | null;
  creator_id?: number | null;
  type?: number | null;
  parent_id?: number | null;
  person_ids?: number[] | null;
  organization_ids?: number[] | null;
  opportunity_ids?: number[] | null;
}): Record<string, unknown> {
  return {
    content: note.content ?? null,
    created_at: note.created_at ?? null,
    updated_at: note.updated_at ?? null,
    parent_id: note.parent_id ?? null,
    person_ids: note.person_ids ?? [],
    organization_ids: note.organization_ids ?? [],
    opportunity_ids: note.opportunity_ids ?? [],
  };
}

export function canonicalFileData(file: {
  name?: string | null;
  size?: number | null;
  created_at?: string | null;
  person_id?: number | null;
  organization_id?: number | null;
  opportunity_id?: number | null;
}): Record<string, unknown> {
  return {
    name: file.name ?? null,
    size: file.size ?? null,
    created_at: file.created_at ?? null,
    person_id: file.person_id ?? null,
    organization_id: file.organization_id ?? null,
    opportunity_id: file.opportunity_id ?? null,
  };
}

export function canonicalOpportunityData(opp: {
  name?: string | null;
  person_ids?: number[] | null;
  organization_ids?: number[] | null;
  list_entries?: unknown[] | null;
}): Record<string, unknown> {
  return {
    name: opp.name ?? null,
    person_ids: opp.person_ids ?? [],
    organization_ids: opp.organization_ids ?? [],
    list_entries: opp.list_entries ?? [],
  };
}

type EmbeddedPerson = {
  id: number;
  first_name?: string | null;
  last_name?: string | null;
  primary_email?: string | null;
  emails?: string[] | null;
};

export function canonicalReminderData(reminder: {
  content?: string | null;
  type: number;
  status: number;
  reset_type?: number | null;
  reminder_days?: number | null;
  due_date?: string | null;
  created_at?: string | null;
  completed_at?: string | null;
  person?: EmbeddedPerson | null;
  organization?: { id: number } | null;
  opportunity?: { id: number } | null;
  owner?: EmbeddedPerson | null;
}): Record<string, unknown> {
  return {
    content: reminder.content ?? null,
    type: REMINDER_TYPE_LABELS[reminder.type] ?? null,
    status: REMINDER_STATUS_LABELS[reminder.status] ?? null,
    reset_type:
      reminder.reset_type != null ? (REMINDER_RESET_TYPE_LABELS[reminder.reset_type] ?? null) : null,
    reminder_days: reminder.reminder_days ?? null,
    due_date: reminder.due_date ?? null,
    created_at: reminder.created_at ?? null,
    completed_at: reminder.completed_at ?? null,
    // Link ids for the onward hops (tagged entity + owner).
    person: reminder.person ?? null,
    organization: reminder.organization ?? null,
    opportunity: reminder.opportunity ?? null,
    owner: reminder.owner ?? null,
  };
}

export function canonicalInteractionData(interaction: {
  id: number;
  type: number;
  date?: string | null;
  title?: string | null;
  subject?: string | null;
  direction?: number | null;
  attendees?: string[] | null;
  start_time?: string | null;
  end_time?: string | null;
  notes?: number[] | null;
  persons?: EmbeddedPerson[] | null;
  from?: EmbeddedPerson | null;
  to?: EmbeddedPerson[] | null;
  cc?: EmbeddedPerson[] | null;
}): Record<string, unknown> {
  // Fold every involved person into ONE list for the People hop — attendees
  // arrive as `persons` on meetings/calls/chats and as `from`/`to`/`cc` on
  // emails.
  const persons = new Map<number, EmbeddedPerson>();
  for (const p of [
    ...(interaction.persons ?? []),
    ...(interaction.from ? [interaction.from] : []),
    ...(interaction.to ?? []),
    ...(interaction.cc ?? []),
  ]) {
    persons.set(p.id, p);
  }
  return {
    type: INTERACTION_TYPE_LABELS[interaction.type] ?? null,
    date: interaction.date ?? null,
    title: interaction.title ?? null,
    subject: interaction.subject ?? null,
    direction:
      interaction.direction != null
        ? (INTERACTION_DIRECTION_LABELS[interaction.direction] ?? null)
        : null,
    attendees: interaction.attendees ?? [],
    start_time: interaction.start_time ?? null,
    end_time: interaction.end_time ?? null,
    notes: interaction.notes ?? [],
    persons: [...persons.values()],
  };
}

export function canonicalRelationshipStrengthData(strength: {
  internal_id: number;
  external_id: number;
  strength: number;
}): Record<string, unknown> {
  return {
    strength: strength.strength,
    internal_id: strength.internal_id,
    external_id: strength.external_id,
  };
}

// ── Noop tracer ──────────────────────────────────────────────────────────────
// AffinityOperations methods take a Tracer; the TG path has no trace sink, so
// supply a structurally-compatible noop (same shape the v3 output uses).

// eslint-disable-next-line @typescript-eslint/no-explicit-any
export function createNoopTracer(): any {
  return {
    add: () => {},
    child: () => createNoopTracer(),
    span: async <T>(fn: (t: unknown) => Promise<T>) => fn(createNoopTracer()),
    writeToContextLogs: async () => {},
  };
}

// ── Custom field value writing (lifted from v3 writeFieldValues) ────────────
// The engine has already resolved each custom field's value (keyed by the
// field's numeric id as a string); this maps each into the Affinity field-value
// API. Read-only (enrichment) fields are filtered upstream by `describe`'s
// `writable: false`, but we double-check here so a stale author config can't
// push a write at one.

/** A write's custom field values, each found among the workspace's fields
 *  and checked, before anything is written. */
export interface CheckedFieldValues {
  entityType: 'organization' | 'person';
  values: Array<{
    key: string;
    fieldDef: AffinityFieldMeta;
    value: unknown;
    /** What is sent: the value as Affinity takes it; for a Person or
     *  Organization valued field written by name, the record the module's
     *  rules found (null when the write creates one, found in the check so a
     *  name that fits more than one record refuses first); or a clear, which
     *  removes the field's values. */
    send: { kind: 'value'; value: unknown } | { kind: 'reference'; found: { id: number } | null } | { kind: 'clear' };
  }>;
  /** The name each list scoped field is published under, by field id. */
  displayNames?: Map<number, string>;
}

/** A value written as nothing clears the field. */
const clears = (value: unknown) => value == null || value === '';

/** Find each custom field value's Affinity field and check the value, so a
 *  write that cannot land fails before the record is created or changed: a
 *  field the workspace does not have, a list's field on a write that is not
 *  on that list, a value the field cannot take (an option it does not have,
 *  text that is not a number or a date, a location given as text), a person
 *  or organisation named by a name more than one record has. Each failure
 *  names the field and the value, and nothing is written. */
export async function checkCustomFieldValues(
  operations: AffinityOperations,
  options: {
    entityType: 'organization' | 'person';
    /** Custom-field values keyed by the field's numeric id (as string). */
    fieldValues: Record<string, unknown>;
    listId?: number;
    /** The target list's own name, when this write lands on a list entry. It is
     *  what strips a list-scoped field's redundant `[<list>] ` prefix, so a
     *  value keyed by the name the per-list type publishes finds its field. */
    listName?: string;
  },
): Promise<CheckedFieldValues> {
  const { entityType, fieldValues, listId, listName } = options;

  const written = Object.entries(fieldValues);
  if (written.length === 0) return { entityType, values: [] };

  const client = operations.getClient();
  const type = entityType === 'organization' ? 'ORGANIZATION' : 'PERSON';
  const fields = await client.getFields({ type, limitToListId: listId });
  // The write arrives keyed by field id where the engine resolved a name, and
  // by a name where it could not. Both spellings of a list-scoped field's name
  // are accepted: the one the per-list type publishes (the list's prefix
  // stripped) and the one Affinity itself carries. They name the same field,
  // and refusing the source system's own name would fail as a warning in a log.
  const displayNames =
    listId != null && listName !== undefined
      ? listScopedFieldDisplayNames({ catalog: fields as AffinityFieldMeta[], listId, listName })
      : undefined;
  const fieldById = new Map<string, AffinityFieldMeta>();
  for (const f of fields) {
    const meta = f as AffinityFieldMeta;
    const published = displayNames?.get(f.id);
    fieldById.set(String(f.id), meta);
    fieldById.set(f.name, meta);
    fieldById.set(f.name.toLowerCase(), meta);
    if (published !== undefined) {
      fieldById.set(published, meta);
      fieldById.set(published.toLowerCase(), meta);
    }
  }
  // An option added in Affinity a moment ago is not in a catalog read up to
  // five minutes before: the catalog is read again once, then the option decides.
  let catalogReadAgain = false;
  const freshOptions = async (fieldDef: ValueField): Promise<ValueField> => {
    if (!catalogReadAgain) {
      catalogReadAgain = true;
      client.forgetFields();
    }
    const again = await client.getFields({ type, limitToListId: listId });
    return again.find((f) => f.id === fieldDef.id) ?? fieldDef;
  };

  const values: CheckedFieldValues['values'] = [];
  for (const [key, value] of written) {
    const fieldDef = fieldById.get(key) ?? fieldById.get(key.toLowerCase());
    if (!fieldDef) {
      // The checker guarantees every authored field exists on the variant, so
      // a name that resolves to nothing here is drift between what `describe`
      // published and what the workspace has — a bug, not a value to skip.
      throw new Error(
        `AffinityAdapter: no Affinity field named "${key}" on this ${listId != null ? 'list entry' : entityType} — ` +
          `the published schema and the workspace disagree.`,
      );
    }
    const label = displayNames?.get(fieldDef.id) ?? fieldDef.name;
    if (fieldDef.list_id && listId == null) {
      throw new WriteNotAppliedError(
        `AffinityAdapter: the field "${label}" belongs to an Affinity list, and this write is on the ${entityType}, not on its entry on that list. ` +
          'Nothing was written. Write the field on the list entry.',
      );
    }
    if (clears(value)) {
      values.push({ key, fieldDef, value, send: { kind: 'clear' } });
      continue;
    }
    if (isReferenceValueType(fieldDef.value_type)) {
      // Searched for and created by its name: anything but text would name a
      // record "[object Object]".
      if (typeof value !== 'string') {
        throw cannotTake({ label, value, takes: `the name of ${fieldDef.value_type === valueType.PERSON ? 'a person' : 'a company'}, as text` });
      }
      const found = await findReference(operations, { fieldDef, value, label: `the field "${label}"` });
      values.push({ key, fieldDef, value, send: { kind: 'reference', found } });
      continue;
    }
    values.push({ key, fieldDef, value, send: { kind: 'value', value: await valueAffinityTakes({ fieldDef, value, label, freshOptions }) } });
  }
  return { entityType, values, ...(displayNames ? { displayNames } : {}) };
}

/** Write the checked custom field values onto the record (and the list entry,
 *  for a list's own fields). */
export async function writeCustomFieldValues(
  operations: AffinityOperations,
  checked: CheckedFieldValues,
  options: { entityId: number; listEntryId?: number },
): Promise<void> {
  if (checked.values.length === 0) return;
  const client = operations.getClient();
  return client.asOneWrite(() => writeCheckedValues(operations, checked, options));
}

async function writeCheckedValues(
  operations: AffinityOperations,
  checked: CheckedFieldValues,
  options: { entityId: number; listEntryId?: number },
): Promise<void> {
  const { entityType, displayNames } = checked;
  const { entityId, listEntryId } = options;
  const client = operations.getClient();

  const entityFieldValues = await client.getFieldValues(
    entityType === 'organization' ? { organization_id: entityId } : { person_id: entityId },
  );
  const listEntryFieldValues = listEntryId
    ? await client.getFieldValues({ list_entry_id: listEntryId })
    : [];
  // A field's rows on the record the value lands on: the list entry's for a
  // list's field, the record's own otherwise. A multi-valued field has several.
  const rowsOf = (fieldDef: AffinityFieldMeta) =>
    fieldDef.list_id
      ? listEntryFieldValues.filter((v) => v.field_id === fieldDef.id)
      : entityFieldValues.filter((v) => v.list_entry_id == null && v.field_id === fieldDef.id);

  const target = listEntryId ? `list entry ${listEntryId}` : `${entityType} ${entityId}`;
  const failed: string[] = [];
  // A field that may have landed makes the whole write one that may have been
  // applied: the run's failure carries it, so nobody runs it again blind. A
  // field that did land does the same, by the rule of every write (`asOneWrite`).
  let mayHaveApplied: unknown;

  for (const { fieldDef, value, send } of checked.values) {
    // An existing value is UPDATED, never skipped: the engine decided what to
    // write (an unchanged value never got this far, and a `?:` on a filled
    // field was dropped upstream), so refusing here would only invert it.
    const existing = rowsOf(fieldDef)[0];

    // Every field is attempted before anything is raised: one field Affinity
    // refuses should not decide the fate of the others, and the author wants to
    // hear about all of them at once, not one per re-run.
    try {
      switch (send.kind) {
        case 'clear':
          // Affinity has no "clear this field" verb: a value row IS the value,
          // so clearing deletes every row the field has here.
          for (const row of rowsOf(fieldDef)) await client.deleteFieldValue({ id: row.id });
          break;
        case 'reference':
        case 'value': {
          const resolved = send.kind === 'value' ? send.value : (send.found ?? (await createReference(operations, { fieldDef, value }))).id;
          if (existing) {
            await client.updateFieldValue({ id: existing.id, value: resolved });
          } else {
            await client.createFieldValue({
              field_id: fieldDef.id,
              value: resolved,
              list_entry_id: fieldDef.list_id && listEntryId ? listEntryId : undefined,
              entity_id: entityId,
            });
          }
          break;
        }
      }
    } catch (err) {
      if (endsTheCall(err)) {
        // A field that may have been written makes the stop part of a write
        // that is half done: "nothing was written" would be a lie.
        if (mayHaveApplied !== undefined) {
          throw new WriteMayHaveAppliedError(`AffinityAdapter: the host ended the call part way through writing fields on ${target}; some fields may have been written`, { cause: err });
        }
        throw err;
      }
      // The value may be keyed by the internal id the adapter resolved the
      // author's name to; the author wrote the field's name, so the failure
      // names that.
      const label = displayNames?.get(fieldDef.id) ?? fieldDef.name;
      logger.warn(`[AffinityAdapter] writeCustomFieldValues: failed to write field "${label}"`, { err });
      failed.push(`"${label}" (${err instanceof Error ? err.message : String(err)})`);
      if (mayHaveApplied === undefined && writeFailureUnder(err)?.code === WRITE_MAY_HAVE_APPLIED_CODE) mayHaveApplied = err;
    }
  }

  // A field that did not land is a failed write, not a log line. There is no
  // per-field channel back to the run, so the run fails naming the record and
  // every field that did not make it.
  if (failed.length > 0) {
    const message = `AffinityAdapter: could not write ${failed.length === 1 ? 'field' : 'fields'} ${failed.join(', ')} on ${target}.`;
    throw new Error(message, mayHaveApplied === undefined ? undefined : { cause: mayHaveApplied });
  }
}

/** The record Affinity takes as a location's value. A program writes any of
 *  its keys; the ones it leaves out are sent as null. */
const writtenLocation = z.strictObject({
  street_address: z.string().nullish(),
  city: z.string().nullish(),
  state: z.string().nullish(),
  country: z.string().nullish(),
  continent: z.string().nullish(),
});

function locationOf(value: unknown) {
  const parsed = writtenLocation.safeParse(value);
  if (!parsed.success) {
    throw new Error(
      'AffinityAdapter: a location field takes a record with any of street_address, city, state, country and continent, ' +
        `each text or null; got ${JSON.stringify(value)}. Text with an address in it is read into those keys by the program first.`,
    );
  }
  const { street_address, city, state, country, continent } = parsed.data;
  return {
    street_address: street_address ?? null,
    city: city ?? null,
    state: state ?? null,
    country: country ?? null,
    continent: continent ?? null,
  };
}

/** The person or organisation a reference field written by name points at,
 *  found by the module's rules, or null. A name more than one record has
 *  refuses, saying how to point the field at the one meant. */
async function findReference(
  operations: AffinityOperations,
  { fieldDef, value, label }: { fieldDef: { value_type: number }; value: unknown; label: string },
): Promise<{ id: number } | null> {
  const name = String(value);
  const person = fieldDef.value_type === valueType.PERSON;
  try {
    return person ? await operations.findMatchingPerson({ name }) : await operations.findMatchingOrganisation({ name });
  } catch (err) {
    if (!(err instanceof AffinityAmbiguousMatch)) throw err;
    throw new AffinityAmbiguousMatch(
      person
        ? `${err.count} people in Affinity are named "${name}", so ${label} cannot tell which one to point at. ` +
            `Write the person with their Email and link them through the field's edge. They are: ${err.records}.`
        : `${err.count} organisations in Affinity are named "${name}", so ${label} cannot tell which one to point at. ` +
            `Write the organisation with its Domain and link it through the field's edge. They are: ${err.records}.`,
      err.count,
      err.records,
    );
  }
}

/** The person or organisation a reference field names, created by that name. */
async function createReference(
  operations: AffinityOperations,
  { fieldDef, value }: { fieldDef: { value_type: number }; value: unknown },
): Promise<{ id: number }> {
  const name = String(value);
  if (fieldDef.value_type === valueType.PERSON) {
    const person = await operations.createPerson({ name });
    if (!person) throw new Error(`AffinityAdapter: no person could be made from the name ${JSON.stringify(name)}.`);
    return person;
  }
  const created = await operations.getClient().createOrganisation({ name });
  return { id: created.id };
}

/** How a value reads in a refusal: its kind and itself. */
function writtenAs(value: unknown): string {
  const kind = typeof value === 'string' ? 'the text' : typeof value === 'number' ? 'the number' : typeof value === 'boolean' ? 'the truth value' : Array.isArray(value) ? 'the list' : 'the record';
  return `${kind} ${JSON.stringify(value)}`;
}

/** A value the field cannot take: the write fails before anything is sent. */
function cannotTake({ label, takes, value }: { label: string; takes: string; value: unknown }): WriteNotAppliedError {
  return new WriteNotAppliedError(`AffinityAdapter: the field "${label}" takes ${takes}; the write gave ${writtenAs(value)}. Nothing was written.`);
}

/** The value as the Affinity field-value API takes it, per the field's
 *  value_type, or a refusal naming the field and the value. A Person or
 *  Organization valued field is not here: its record is found when the values
 *  are checked (`findReference`). */
type ValueField = Pick<AffinityFieldMeta, 'id' | 'value_type' | 'dropdown_options'>;

export async function valueAffinityTakes({
  fieldDef,
  value,
  label,
  freshOptions,
}: {
  fieldDef: ValueField;
  value: unknown;
  label: string;
  /** The field as a catalog read again now has it, for an option not yet seen. */
  freshOptions: (fieldDef: ValueField) => Promise<ValueField>;
}): Promise<unknown> {
  switch (fieldDef.value_type) {
    case valueType.LOCATION:
      return locationOf(value);
    case valueType.RANKED_DROPDOWN: {
      const optionOf = (field: ValueField) => field.dropdown_options?.find((opt) => opt.text === String(value));
      const option = optionOf(fieldDef) ?? optionOf(await freshOptions(fieldDef));
      if (option) return option.id;
      const known = (await freshOptions(fieldDef)).dropdown_options ?? [];
      throw cannotTake({ label, value, takes: `one of its options (${known.map((opt) => JSON.stringify(opt.text)).join(', ') || 'it has none'})` });
    }
    case valueType.NUMBER: {
      const number = typeof value === 'number' ? value : typeof value === 'string' && value.trim() !== '' ? Number(value) : NaN;
      if (!Number.isFinite(number)) throw cannotTake({ label, value, takes: 'a number' });
      return number;
    }
    case valueType.DATE: {
      const date = new Date(String(value));
      if (Number.isNaN(date.getTime())) throw cannotTake({ label, value, takes: 'a date' });
      return date.toISOString();
    }
  }
  // TEXT, DROPDOWN, and other types: written as text.
  if (typeof value === 'string' || typeof value === 'number' || typeof value === 'boolean') return String(value);
  throw cannotTake({ label, value, takes: 'text, a number or a truth value' });
}

/**
 * The READ inverse of `valueAffinityTakes`'s dropdown branch: a raw field-value
 * an option id → the option's TEXT. It lives next to its inverse so the two
 * can't drift — the write turns a label into an id, the read turns that id back
 * into the same label, and `describe` publishes exactly those labels as the
 * field's `enumValues` (schema_catalog's `customFieldDescriptor`). A read that
 * surfaced the raw id would break the descriptor's own promise: the value would
 * not be one of the `enumValues` the author was offered.
 *
 * Affinity returns dropdowns in three different wire shapes, and all three land
 * on the same label:
 *   • RANKED_DROPDOWN — the whole option object (`{id, rank, text}`); its
 *     `text` IS the label (see `fieldValuesValidator` in the api client).
 *   • DROPDOWN — either the option's id, or the label text already.
 * So an object yields its `text`, a number resolves through `dropdown_options`,
 * and a string is already a label and passes through.
 *
 * A value that matches no option passes through rather than becoming null: a
 * value we cannot name is still a value, and dropping it would be the silent
 * emptiness this decode exists to remove.
 */
export function decodeFieldValue(
  fieldDef: { value_type: number; dropdown_options?: { id: number; text: string }[] | null },
  value: unknown,
): unknown {
  const isDropdown =
    fieldDef.value_type === valueType.DROPDOWN || fieldDef.value_type === valueType.RANKED_DROPDOWN;
  if (!isDropdown || value == null) return value;

  if (typeof value === 'object') {
    const text = (value as { text?: unknown }).text;
    return typeof text === 'string' ? text : value;
  }
  const option = fieldDef.dropdown_options?.find((opt) => opt.id === value);
  return option ? option.text : value;
}

// ── Field partitioning ───────────────────────────────────────────────────────
// The engine hands `WriteInput.fields` keyed by our descriptor field ids:
// built-in ids (`name`, `domain`, `email`, …) and custom-field numeric ids.
// Split them so the entity create/update path consumes built-ins while the
// custom-field writer consumes the rest.

const ORG_BUILTIN_IDS = new Set(['name', 'domain', 'domains']);
const PERSON_BUILTIN_IDS = new Set(['firstName', 'lastName', 'name', 'email', 'emails']);

export function partitionFields(
  entityType: 'organization' | 'person',
  fields: Record<string, unknown>,
): { builtins: Record<string, unknown>; custom: Record<string, unknown> } {
  const builtinIds = entityType === 'organization' ? ORG_BUILTIN_IDS : PERSON_BUILTIN_IDS;
  const builtins: Record<string, unknown> = {};
  const custom: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(fields)) {
    if (builtinIds.has(k)) builtins[k] = v;
    else custom[k] = v;
  }
  return { builtins, custom };
}

function str(v: unknown): string | undefined {
  if (v == null) return undefined;
  const s = Array.isArray(v) ? String(v[0] ?? '') : String(v);
  return s.length ? s : undefined;
}

export function readOrgBuiltins(fields: Record<string, unknown>): { name?: string; domain?: string } {
  return { name: str(fields.name), domain: str(fields.domain) };
}

/** The person identity a write carries. `name` is what MATCHING searches on:
 *  the halves joined by one space. A CREATE writes the halves as the author
 *  gave them. */
export function readPersonBuiltins(fields: Record<string, unknown>): {
  name?: string;
  firstName?: string;
  lastName?: string;
  email?: string;
} {
  const firstName = str(fields.firstName);
  const lastName = str(fields.lastName);
  const name = [firstName, lastName].filter(Boolean).join(' ') || undefined;
  return { name, firstName, lastName, email: str(fields.email) };
}

// ── Current custom-field values (for the engine's write-semantics gate) ──────
// The movement engine reads current values via `readRecord` and applies write
// semantics ITSELF — overwrite no-op suppression and `?:` set-if-empty — before
// handing the adapter the fields to write. It looks each value up by the
// field's DISPLAY NAME (the currency the author wrote), so `readRecord` must
// return current custom-field values keyed by display name, or `?:` silently
// clobbers (an unseen current value reads as empty → always written).

/**
 * Which record's custom-field values to read. Each scope reads its OWN values
 * and never merges another's: an entity's values and the values on that
 * entity's list entries are different records with different lifecycles.
 *
 * There is deliberately no `opportunity` scope. Opportunities publish no custom
 * fields on this surface (`schema_catalog.customFieldEntityType` returns null
 * for them, and the v1 `/fields` catalog is only queryable for PERSON and
 * ORGANIZATION), so an opportunity position can never resolve a custom field
 * to read. Adding a fetch for one would be unreachable code that merely looks
 * like a promise.
 */
export type AffinityCustomFieldScope =
  | { kind: 'entity'; entityType: 'organization' | 'person'; entityId: number }
  /** A list entry's LIST-SCOPED values. The catalog its fields are named from
   *  is the list's own entity kind (an org list's fields are ORGANIZATION
   *  fields carrying a `list_id`), and the list's id and name are what name
   *  those fields the way the entry's own type publishes them. */
  | {
      kind: 'list-entry';
      listEntryId: number;
      /** Absent: the workspace's whole catalog, where an opportunity list's
       *  columns are. */
      catalogType?: 'ORGANIZATION' | 'PERSON';
      listId?: number;
      listName?: string;
    };

/** A field's current value rows, decoded, with the field meta they came from.
 *  `values` holds every row in API order — a single-value field has one, an
 *  `allows_multiple` field has one per linked value. Consumers project this to
 *  the shape they need; keeping the rows un-collapsed here is what lets them
 *  differ without disagreeing about what the values ARE. */
export interface AffinityCustomFieldValue {
  field: AffinityFieldMeta;
  values: unknown[];
}

/** One `/field-values` row, in the subset every reader here consumes. */
export interface AffinityFieldValueRow {
  field_id: number;
  list_entry_id?: number | null;
  value?: unknown;
}

/**
 * THE reader for a record's current custom-field values, keyed by DISPLAY NAME
 * (the currency both the engine's write-semantics gate and the author's
 * `co.\`Stage\`` are written in). Values are decoded through `decodeFieldValue`,
 * so a dropdown reads as its label everywhere.
 *
 * Both the expression read path (`getFieldValue`) and the no-op detection read
 * (`readRecord`) come through here, so they cannot disagree about what a
 * record's current values are.
 */
export async function readCustomFieldValues(
  operations: AffinityOperations,
  scope: AffinityCustomFieldScope,
  /** Rows and catalog the caller already holds. A list entry's own rows are
   *  what NAME its list when the position's type did not pin one, so the
   *  caller that discovered the list has already paid for them; re-fetching
   *  here would ask Affinity the same question twice per read. */
  options?: { catalog?: AffinityFieldMeta[]; values?: AffinityFieldValueRow[] },
): Promise<Map<string, AffinityCustomFieldValue>> {
  const client = operations.getClient();
  const catalogType =
    scope.kind === 'entity'
      ? scope.entityType === 'organization'
        ? 'ORGANIZATION'
        : 'PERSON'
      : scope.catalogType;
  const [fields, values] = await Promise.all([
    options?.catalog ?? client.getFields(catalogType !== undefined ? { type: catalogType } : {}),
    options?.values ??
      client.getFieldValues(
        scope.kind === 'list-entry'
          ? { list_entry_id: scope.listEntryId }
          : scope.entityType === 'organization'
            ? { organization_id: scope.entityId }
            : { person_id: scope.entityId },
      ),
  ]);
  const fieldById = new Map((fields as AffinityFieldMeta[]).map((f) => [f.id, f]));
  // Keyed by the name the position's OWN type publishes: on a per-list entry
  // that is the field without its list's prefix, which is what the author wrote
  // and so what a `?:` fill and a no-change comparison have to key on.
  const displayNames =
    scope.kind === 'list-entry' && scope.listId != null && scope.listName !== undefined
      ? listScopedFieldDisplayNames({
          catalog: fields as AffinityFieldMeta[],
          listId: scope.listId,
          listName: scope.listName,
        })
      : undefined;

  const grouped = new Map<string, AffinityCustomFieldValue>();
  for (const v of values) {
    // An entity-scoped query (`?organization_id=`) also returns the rows on
    // that entity's LIST ENTRIES. Those belong to the entry's own scope, so
    // they are never the entity's values.
    if (scope.kind === 'entity' && v.list_entry_id != null) continue;
    const field = fieldById.get(v.field_id);
    if (!field) continue;
    const name = displayNames?.get(field.id) ?? field.name;
    const entry = grouped.get(name) ?? { field, values: [] };
    entry.values.push(decodeFieldValue(field, (v as { value?: unknown }).value ?? null));
    grouped.set(name, entry);
  }
  return grouped;
}

export async function readCustomFieldCurrentValues(
  operations: AffinityOperations,
  options: { entityType: 'organization' | 'person'; entityId: number },
): Promise<Record<string, unknown>> {
  const grouped = await readCustomFieldValues(operations, {
    kind: 'entity',
    entityType: options.entityType,
    entityId: options.entityId,
  });
  const result: Record<string, unknown> = {};
  for (const [displayName, { values }] of grouped) {
    // A multi-value field has several rows; the last wins. The engine only
    // needs "is there a current value" (for `?:`) and exact equality (for
    // no-op suppression), so a representative value is sufficient.
    result[displayName] = values[values.length - 1] ?? null;
  }
  return result;
}

// ── Custom-reference edge writes (parentLinks) ───────────────────────────────
// A Person/Organization-valued custom field is an EDGE — `describe` surfaces it
// in `references[]`, so a linked write `write org -[:Champion]-> person` reaches
// the adapter as a `parentLink` on the CHILD (person), carrying the parent (org)
// and the resolved reference fieldId. Here we set that reference on the parent
// to point at the newly-written child — the mirror of Attio's parent-ref
// linking. Built-in person↔org association edges resolve to a NON-numeric
// fieldId ('people'/'organizations') and are wired by the entity create paths,
// so they're skipped here.

/** Whether an Affinity reference field-value already points at `id` (the value
 *  is a single record id, an array of them, or null). */
function referenceValueIncludes(value: unknown, id: number): boolean {
  if (Array.isArray(value)) return value.includes(id);
  return value === id;
}

/**
 * The record that HOLDS a custom reference pointing at the child. An entity
 * holds its own fields. A LIST ENTRY holds its list's fields — and a value on
 * an entry is addressed by BOTH the entry and the record the entry stands for,
 * which is why the entry's own entity travels with it.
 */
export type AffinityReferenceHolder =
  | { kind: 'entity'; entityType: 'organization' | 'person'; entityId: number }
  | {
      kind: 'list-entry';
      listEntryId: number;
      listId: number;
      listName: string | undefined;
      catalogType: 'ORGANIZATION' | 'PERSON';
      entityId: number;
    };

/** Which record a parent link's position stands for. Only the adapter knows —
 *  a per-list type's name resolves through its live list cache. */
export type ReferenceHolderResolver = (
  parent: ParentLink,
) => Promise<AffinityReferenceHolder | null>;

/**
 * Resolve a parentLink's edge to the custom REFERENCE field it names on the
 * holder, or null when the edge isn't a custom reference (a built-in person↔org
 * association edge, an unknown name, or a non-reference field). The edge
 * arrives in the adapter's write currency (`ref.name ?? ref.fieldId` from the
 * name resolver), so a field matches by its numeric id, by Affinity's own name,
 * or by the name its holder's type publishes — on a list entry that is the name
 * with the list's prefix off, the same rule `describe` named the edge by.
 * Read-only (enrichment) fields are never link targets.
 *
 * A holder only ever offers its OWN fields: an entity's are the unscoped ones,
 * an entry's are its list's. Nothing else can hold them.
 */
export async function referenceFieldOn(
  operations: AffinityOperations,
  holder: AffinityReferenceHolder,
  edgeName: string,
): Promise<AffinityFieldMeta | null> {
  const fields = (await operations.getClient().getFields(
    holder.kind === 'list-entry'
      ? { type: holder.catalogType, limitToListId: holder.listId }
      : { type: holder.entityType === 'organization' ? 'ORGANIZATION' : 'PERSON' },
  )) as AffinityFieldMeta[];
  const published =
    holder.kind === 'list-entry' && holder.listName !== undefined
      ? listScopedFieldDisplayNames({
          catalog: fields,
          listId: holder.listId,
          listName: holder.listName,
        })
      : undefined;
  const onHolder = (f: AffinityFieldMeta): boolean =>
    holder.kind === 'list-entry' ? f.list_id === holder.listId : f.list_id == null;

  const fieldDef = fields.find(
    (f) =>
      onHolder(f) &&
      (String(f.id) === edgeName || f.name === edgeName || published?.get(f.id) === edgeName),
  );
  if (!fieldDef) return null;
  if (!isReferenceValueType(fieldDef.value_type)) return null;
  return fieldDef;
}

/** The entity-shaped question: does this edge name a custom reference on an
 *  org/person? Asked by the employer-association detector, which has to tell a
 *  parent org that EMPLOYS the person from one that merely points at them. */
export async function customReferenceFieldFor(
  operations: AffinityOperations,
  entityType: 'organization' | 'person',
  edgeName: string,
): Promise<AffinityFieldMeta | null> {
  return referenceFieldOn(operations, { kind: 'entity', entityType, entityId: 0 }, edgeName);
}

/** The value rows a holder itself owns for one reference field. An entity's own
 *  rows only — the rows on its list entries belong to those entries. */
async function referenceRowsOn(
  operations: AffinityOperations,
  holder: AffinityReferenceHolder,
  fieldDef: AffinityFieldMeta,
) {
  const rows = await operations.getClient().getFieldValues(
    holder.kind === 'list-entry'
      ? { list_entry_id: holder.listEntryId }
      : holder.entityType === 'organization'
        ? { organization_id: holder.entityId }
        : { person_id: holder.entityId },
  );
  return rows.filter(
    (v) => v.field_id === fieldDef.id && (holder.kind === 'list-entry' || v.list_entry_id == null),
  );
}

/**
 * Point one of the holder's reference fields at a record — the single act
 * behind both a linked write (the child was just created) and a standalone
 * `link` (both records already existed). Idempotent: a row already naming the
 * target is left alone and nothing is sent.
 *
 * A MULTI-valued reference is one row per linked record, so a new target is
 * appended and the existing links survive. A SINGLE-valued one holds one row,
 * so a new target REPLACES what is there — an in-place `PUT` of the row's
 * value, not a delete and a re-create: the row is the field, and severing it
 * first would leave the field empty if the write that follows failed.
 *
 * Returns whether anything changed, which is what `linkRecords` reports.
 */
export async function assertCustomReference(
  operations: AffinityOperations,
  options: {
    holder: AffinityReferenceHolder;
    fieldDef: AffinityFieldMeta;
    targetId: number;
  },
): Promise<boolean> {
  const { holder, fieldDef, targetId } = options;
  const client = operations.getClient();
  const existing = await referenceRowsOn(operations, holder, fieldDef);
  if (existing.some((v) => referenceValueIncludes((v as { value?: unknown }).value, targetId))) {
    return false;
  }

  // A list-scoped value hangs off the ENTRY; `entity_id` still names the
  // record the entry stands for, which is how Affinity addresses it.
  const onEntry = holder.kind === 'list-entry' ? { list_entry_id: holder.listEntryId } : {};
  // A link that did not land fails the write, like any other field: the
  // record it was supposed to point at exists, and nothing downstream can
  // tell that it points at nothing.
  if (!fieldDef.allows_multiple && existing[0]) {
    await client.updateFieldValue({ id: existing[0].id, value: targetId });
  } else {
    await client.createFieldValue({
      field_id: fieldDef.id,
      entity_id: holder.entityId,
      value: targetId,
      ...onEntry,
    });
  }
  return true;
}

/**
 * Stop one of the holder's reference fields pointing at a record — the inverse
 * assert. Affinity has no "clear this field": a value row IS the value, so the
 * rows naming the target are deleted, which drops one target from a
 * multi-valued reference and empties a single-valued one. A field that never
 * pointed there is a quiet no-op, as `unlink` promises.
 */
export async function severCustomReference(
  operations: AffinityOperations,
  options: {
    holder: AffinityReferenceHolder;
    fieldDef: AffinityFieldMeta;
    targetId: number;
  },
): Promise<boolean> {
  const { holder, fieldDef, targetId } = options;
  const client = operations.getClient();
  const pointing = (await referenceRowsOn(operations, holder, fieldDef)).filter((v) =>
    referenceValueIncludes((v as { value?: unknown }).value, targetId),
  );
  if (pointing.length === 0) return false;
  for (const row of pointing) await client.deleteFieldValue({ id: row.id });
  return true;
}

export async function applyCustomReferenceParentLinks(
  operations: AffinityOperations,
  options: {
    childExternalId: string;
    write: Pick<WriteInput, 'parentLinks'>;
    holderFor: ReferenceHolderResolver;
  },
): Promise<ParentLinkPass> {
  const outcome = { handled: 0, made: 0 };
  const childId = Number(options.childExternalId);
  if (!Number.isInteger(childId)) return outcome;

  for (const parent of writeParentLinks(options.write)) {
    const holder = await options.holderFor(parent);
    if (!holder) continue;

    const fieldDef = await referenceFieldOn(operations, holder, parent.edgeName);
    if (!fieldDef) continue; // not a custom reference — handled elsewhere

    outcome.handled += 1;
    if (await assertCustomReference(operations, { holder, fieldDef, targetId: childId })) {
      outcome.made += 1;
    }
  }
  return outcome;
}

/** How many of a write's parents one pass accounted for, and how many of those
 *  it actually connected. Both numbers are needed to answer for the whole
 *  parent set: a parent no pass accounted for is one this system cannot attach.
 */
export interface ParentLinkPass {
  handled: number;
  made: number;
}

/**
 * The write's association, from the two ways Affinity connects a child to a
 * parent: the built-in person↔organization employer association, and a custom
 * reference field on one side or the other. A parent NEITHER pass accounted
 * for is one this workspace has no way to attach an existing record along, so
 * the write says so rather than reporting an attach that never happened.
 */
export function combineParentAssociation(input: {
  parents: number;
  passes: ParentLinkPass[];
}): ParentAssociation {
  if (input.parents === 0) return 'none';
  const handled = input.passes.reduce((n, p) => n + p.handled, 0);
  const made = input.passes.reduce((n, p) => n + p.made, 0);
  if (handled < input.parents) return 'unsupported';
  return made > 0 ? 'made' : 'already';
}
