// An arrival's records read by the names a program writes, and as their
// record types declare them, against the tables of cases listen-fire's Rust
// is held to as well (packages/engine-contracts/conformance/
// listen-field-names.json and listen-field-lists.json).

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { z } from 'zod';

import type { InstanceSchema } from 'movement-lang';

import { declaredArrival, fieldIdsOf, namedArrival, namedFields } from '../listen_plans';

interface FieldNamesCase {
  case: string;
  fieldIds: Record<string, string>;
  fields: Record<string, unknown>;
  named: Record<string, unknown>;
}

// Test data, not a published export: read where the repository keeps it.
const cases: { cases: FieldNamesCase[] } = JSON.parse(readFileSync(join(__dirname, '../../../../../engine-contracts/conformance/listen-field-names.json'), 'utf8'));

describe("an arrival's fields, by the names a program reads them by", () => {
  it.each(cases.cases)('$case', ({ fieldIds, fields, named }) => {
    expect(namedFields(fields, fieldIds)).toEqual(named);
  });

  it('reads each record by the record type it states, and leaves one that states none as it came', () => {
    const ids = { Email: { Subject: 'subject' }, Thread: { Topic: 'topic' } };
    const arrival = {
      edge: 'Emails',
      identity: 'm1',
      landing: { recordType: 'Email', fields: { subject: 'Hello' } },
      parents: [{ recordType: 'Thread', fields: { topic: 'Deals' } }, null, { fields: { subject: 'untyped' } }],
    };
    expect(namedArrival(arrival, ids)).toEqual({
      edge: 'Emails',
      identity: 'm1',
      landing: { recordType: 'Email', fields: { subject: 'Hello', Subject: 'Hello' } },
      parents: [{ recordType: 'Thread', fields: { topic: 'Deals', Topic: 'Deals' } }, null, { fields: { subject: 'untyped' } }],
    });
  });
});

const isInstanceSchema = (value: unknown): value is InstanceSchema =>
  typeof value === 'object' && value !== null && 'positions' in value && typeof value.positions === 'object' && value.positions !== null;

const lists = z
  .object({
    about: z.string(),
    schema: z.custom<InstanceSchema>(isInstanceSchema, 'an instance schema'),
    cases: z.array(
      z
        .object({ case: z.string(), recordType: z.string().optional(), fields: z.record(z.string(), z.unknown()), unknown: z.array(z.string()).optional(), judged: z.record(z.string(), z.unknown()) })
        .strict(),
    ),
  })
  .strict()
  .parse(JSON.parse(readFileSync(join(__dirname, '../../../../../engine-contracts/conformance/listen-field-lists.json'), 'utf8')));

describe("an arrival's records, as their record types declare them", () => {
  it.each(lists.cases)('$case', ({ recordType, fields, unknown, judged }) => {
    const landing = { ...(recordType !== undefined ? { recordType } : {}), fields, ...(unknown !== undefined ? { unknown } : {}) };
    const arrival = { edge: 'Records', identity: 'r1', landing, parents: [landing, null] };
    const heard = declaredArrival(namedArrival(arrival, fieldIdsOf(lists.schema)), lists.schema);
    expect(heard.landing.fields).toEqual(judged);
    expect(heard.parents?.[0]?.fields).toEqual(judged);
    expect(heard.parents?.[1]).toBeNull();
  });
});
