// The Pipedrive type graph: the entry surface and every type descriptor.
//
// An account reaches its deals, persons and organizations. A deal leads to its
// person and its organization, a person to its organization: each along an edge
// named for what it lands on, so a program follows a link without an id.
// Everything here is static (no credential, no network), so `describe` is free.

import type { SchemaEntryPoint, SchemaFieldDescriptor, SchemaReferenceDescriptor, SchemaTypeDescriptor } from 'movement-engine/public/catalog';

import { META_RECORD_TYPE } from 'movement-engine/public/catalog';
import {
  PIPEDRIVE_ACCOUNT_DISPLAY_NAME,
  PIPEDRIVE_ACCOUNT_TYPE_ID,
  PIPEDRIVE_DEALS_COLLECTION,
  PIPEDRIVE_DEAL_DISPLAY_NAME,
  PIPEDRIVE_DEAL_STATUSES,
  PIPEDRIVE_DEAL_TYPE_ID,
  PIPEDRIVE_ORGANIZATIONS_COLLECTION,
  PIPEDRIVE_ORGANIZATION_DISPLAY_NAME,
  PIPEDRIVE_ORGANIZATION_EDGE,
  PIPEDRIVE_ORGANIZATION_EDGE_NAME,
  PIPEDRIVE_ORGANIZATION_TYPE_ID,
  PIPEDRIVE_PERSONS_COLLECTION,
  PIPEDRIVE_PERSON_DISPLAY_NAME,
  PIPEDRIVE_PERSON_EDGE,
  PIPEDRIVE_PERSON_EDGE_NAME,
  PIPEDRIVE_PERSON_TYPE_ID,
} from './types';

function field(
  fieldId: string,
  displayName: string,
  kind: SchemaFieldDescriptor['kind'],
  extra: Partial<SchemaFieldDescriptor> = {},
): SchemaFieldDescriptor {
  return { fieldId, displayName, kind, writable: false, required: false, ...extra };
}

/** A field a `write` may set when it creates the record. */
function writableField(fieldId: string, displayName: string, kind: SchemaFieldDescriptor['kind'], extra: Partial<SchemaFieldDescriptor> = {}): SchemaFieldDescriptor {
  return field(fieldId, displayName, kind, { writable: true, ...extra });
}

const DEALS_DESCRIPTION = 'Your deals, oldest first (by id). Every WHERE runs over what comes back: Pipedrive is asked for no filter.';
const PERSONS_DESCRIPTION = 'Your persons (contacts), oldest first. Every WHERE runs over what comes back. A person is created with `write pd-[:Persons]-> { Name: "Ada" }`.';
const ORGANIZATIONS_DESCRIPTION = 'Your organizations, oldest first. Every WHERE runs over what comes back.';

export function pipedriveEntryPoints(): SchemaEntryPoint[] {
  return [
    { typeId: PIPEDRIVE_DEAL_TYPE_ID, displayName: PIPEDRIVE_DEAL_DISPLAY_NAME, writable: false, readable: true, collectionName: PIPEDRIVE_DEALS_COLLECTION, description: DEALS_DESCRIPTION },
    { typeId: PIPEDRIVE_PERSON_TYPE_ID, displayName: PIPEDRIVE_PERSON_DISPLAY_NAME, writable: true, readable: true, collectionName: PIPEDRIVE_PERSONS_COLLECTION, description: PERSONS_DESCRIPTION },
    { typeId: PIPEDRIVE_ORGANIZATION_TYPE_ID, displayName: PIPEDRIVE_ORGANIZATION_DISPLAY_NAME, writable: false, readable: true, collectionName: PIPEDRIVE_ORGANIZATIONS_COLLECTION, description: ORGANIZATIONS_DESCRIPTION },
  ];
}

/** The account meta node: what this connection is, and the edges leaving it. */
export const PIPEDRIVE_ROOT: SchemaTypeDescriptor = {
  typeId: META_RECORD_TYPE,
  displayName: PIPEDRIVE_ACCOUNT_DISPLAY_NAME,
  description: 'The Pipedrive account the API token belongs to. Walk `Deals`, `Persons` or `Organizations`.',
  fields: [],
  references: [
    { fieldId: PIPEDRIVE_DEALS_COLLECTION, targetTypeId: PIPEDRIVE_DEAL_TYPE_ID, cardinality: 'many', direction: 'outgoing', name: PIPEDRIVE_DEALS_COLLECTION, description: DEALS_DESCRIPTION },
    { fieldId: PIPEDRIVE_PERSONS_COLLECTION, targetTypeId: PIPEDRIVE_PERSON_TYPE_ID, cardinality: 'many', direction: 'outgoing', name: PIPEDRIVE_PERSONS_COLLECTION, description: PERSONS_DESCRIPTION },
    { fieldId: PIPEDRIVE_ORGANIZATIONS_COLLECTION, targetTypeId: PIPEDRIVE_ORGANIZATION_TYPE_ID, cardinality: 'many', direction: 'outgoing', name: PIPEDRIVE_ORGANIZATIONS_COLLECTION, description: ORGANIZATIONS_DESCRIPTION },
  ],
};

const PERSON_EDGE: SchemaReferenceDescriptor = {
  fieldId: PIPEDRIVE_PERSON_EDGE,
  targetTypeId: PIPEDRIVE_PERSON_TYPE_ID,
  cardinality: 'one',
  direction: 'outgoing',
  name: PIPEDRIVE_PERSON_EDGE_NAME,
  description: 'The person the deal is with; nothing for a deal linked to no person.',
};

const ORGANIZATION_EDGE: SchemaReferenceDescriptor = {
  fieldId: PIPEDRIVE_ORGANIZATION_EDGE,
  targetTypeId: PIPEDRIVE_ORGANIZATION_TYPE_ID,
  cardinality: 'one',
  direction: 'outgoing',
  name: PIPEDRIVE_ORGANIZATION_EDGE_NAME,
  description: 'The organization it belongs to; nothing when it is linked to none.',
};

const DEAL_DESCRIPTOR: SchemaTypeDescriptor = {
  typeId: PIPEDRIVE_DEAL_TYPE_ID,
  displayName: PIPEDRIVE_DEAL_DISPLAY_NAME,
  description: 'A deal: what is being sold, its value and where it stands. Walk `Person` and `Organization`.',
  fields: [
    field('id', 'Id', 'string', { required: true, description: 'The deal id.' }),
    field('title', 'Title', 'string', { required: true }),
    field('value', 'Value', 'number', { description: 'In `Currency`.' }),
    field('currency', 'Currency', 'string', { description: 'The three-letter ISO code (`USD`).' }),
    field('status', 'Status', 'enum', { enumValues: [...PIPEDRIVE_DEAL_STATUSES] }),
    field('stage_id', 'Stage Id', 'number'),
    field('pipeline_id', 'Pipeline Id', 'number'),
    field('owner_id', 'Owner Id', 'number'),
    field('probability', 'Probability', 'number'),
    field('expected_close_date', 'Expected Close Date', 'date'),
    field('add_time', 'Add Time', 'date'),
    field('update_time', 'Update Time', 'date'),
    field('close_time', 'Close Time', 'date'),
    field('won_time', 'Won Time', 'date'),
    field('lost_time', 'Lost Time', 'date'),
    field('lost_reason', 'Lost Reason', 'string'),
    field('is_archived', 'Is Archived', 'boolean'),
    field('person_id', 'Person Id', 'string', { description: 'The linked person’s id; walk `Person` rather than handle it.' }),
    field('org_id', 'Org Id', 'string', { description: 'The linked organization’s id; walk `Organization` rather than handle it.' }),
  ],
  references: [PERSON_EDGE, ORGANIZATION_EDGE],
};

const PERSON_DESCRIPTOR: SchemaTypeDescriptor = {
  typeId: PIPEDRIVE_PERSON_TYPE_ID,
  displayName: PIPEDRIVE_PERSON_DISPLAY_NAME,
  description: 'A person: a contact with their emails and phones. Walk `Organization`.',
  fields: [
    field('id', 'Id', 'string', { required: true, description: 'The person id.' }),
    writableField('name', 'Name', 'string', { required: true, description: 'The full name. Pipedrive takes either this or a first and last name.' }),
    field('first_name', 'First Name', 'string'),
    field('last_name', 'Last Name', 'string'),
    writableField('email', 'Email', 'string', { description: 'The primary email. Written, it becomes the person’s one primary email.' }),
    field('emails', 'Emails', 'json', { description: 'Every email: `{ value, primary, label }`.' }),
    writableField('phone', 'Phone', 'string', { description: 'The primary phone. Written, it becomes the person’s one primary phone.' }),
    field('phones', 'Phones', 'json', { description: 'Every phone: `{ value, primary, label }`.' }),
    field('job_title', 'Job Title', 'string'),
    field('owner_id', 'Owner Id', 'number'),
    field('add_time', 'Add Time', 'date'),
    field('update_time', 'Update Time', 'date'),
    field('org_id', 'Org Id', 'string', { description: 'The linked organization’s id; walk `Organization` rather than handle it.' }),
  ],
  references: [ORGANIZATION_EDGE],
};

const ORGANIZATION_DESCRIPTOR: SchemaTypeDescriptor = {
  typeId: PIPEDRIVE_ORGANIZATION_TYPE_ID,
  displayName: PIPEDRIVE_ORGANIZATION_DISPLAY_NAME,
  description: 'An organization: a company the persons and deals belong to.',
  fields: [
    field('id', 'Id', 'string', { required: true, description: 'The organization id.' }),
    field('name', 'Name', 'string', { required: true }),
    field('website', 'Website', 'string'),
    field('address', 'Address', 'string', { description: 'The address as one line.' }),
    field('owner_id', 'Owner Id', 'number'),
    field('add_time', 'Add Time', 'date'),
    field('update_time', 'Update Time', 'date'),
  ],
  references: [],
};

const DESCRIPTORS: Record<string, SchemaTypeDescriptor> = {
  [PIPEDRIVE_DEAL_TYPE_ID]: DEAL_DESCRIPTOR,
  [PIPEDRIVE_PERSON_TYPE_ID]: PERSON_DESCRIPTOR,
  [PIPEDRIVE_ORGANIZATION_TYPE_ID]: ORGANIZATION_DESCRIPTOR,
};

/** The account meta descriptor, addressed by type id (author-time
 *  introspection reaches it that way). */
export const PIPEDRIVE_ACCOUNT_DESCRIPTOR: SchemaTypeDescriptor = { ...PIPEDRIVE_ROOT, typeId: PIPEDRIVE_ACCOUNT_TYPE_ID };

/** `describe` over an already-resolved internal type id; null for one this
 *  adapter does not own. */
export function describePipedriveType(typeId: string): SchemaTypeDescriptor | null {
  return DESCRIPTORS[typeId] ?? null;
}
