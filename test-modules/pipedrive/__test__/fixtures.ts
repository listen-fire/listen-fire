// Pipedrive objects as the v2 API answers them (from the generated v2 models of
// Pipedrive's own client): ids are integers, links are plain ids.

import type { Json } from './fake_pipedrive';

export type { Json };

export function pipedriveOrganization(over: Json = {}): Json {
  return {
    id: 7,
    name: 'Acme Corp',
    owner_id: 1,
    add_time: '2026-01-02T03:04:05Z',
    update_time: null,
    is_deleted: false,
    visible_to: 3,
    address: { value: '1 Main St, Springfield' },
    label_ids: [],
    website: 'https://acme.example',
    linkedin: null,
    industry: null,
    annual_revenue: null,
    employee_count: null,
    custom_fields: {},
    ...over,
  };
}

export function pipedrivePerson(over: Json = {}): Json {
  return {
    id: 5,
    name: 'Ada Lovelace',
    first_name: 'Ada',
    last_name: 'Lovelace',
    owner_id: 1,
    org_id: 7,
    add_time: '2026-01-03T03:04:05Z',
    update_time: null,
    emails: [
      { value: 'ada.old@example.com', primary: false, label: 'home' },
      { value: 'ada@acme.example', primary: true, label: 'work' },
    ],
    phones: [{ value: '+441234567', primary: true, label: 'work' }],
    is_deleted: false,
    visible_to: 3,
    label_ids: [],
    job_title: 'Analyst',
    custom_fields: {},
    ...over,
  };
}

export function pipedriveDeal(over: Json = {}): Json {
  return {
    id: 11,
    title: 'Acme renewal',
    owner_id: 1,
    person_id: 5,
    org_id: 7,
    pipeline_id: 1,
    stage_id: 2,
    value: 5000,
    currency: 'USD',
    add_time: '2026-02-01T00:00:00Z',
    update_time: '2026-02-02T00:00:00Z',
    stage_change_time: null,
    is_deleted: false,
    is_archived: false,
    status: 'open',
    probability: 50,
    lost_reason: null,
    visible_to: 3,
    close_time: null,
    won_time: null,
    lost_time: null,
    expected_close_date: '2026-06-30',
    label_ids: [],
    custom_fields: {},
    ...over,
  };
}
