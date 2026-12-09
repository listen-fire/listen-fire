// Pipedrive adapter: the names the rest of the package shares and the flat
// payloads positions carry.
//
// A position's `recordType` is the display name; the `pipedrive:*` type ids
// below are this adapter's private currency and never ride a position
// (module-kit adapter/base.ts).

export const PIPEDRIVE_ADAPTER_TYPE = 'pipedrive';

export const PIPEDRIVE_ACCOUNT_TYPE_ID = 'pipedrive:account';
export const PIPEDRIVE_ACCOUNT_DISPLAY_NAME = 'Pipedrive';

export const PIPEDRIVE_DEAL_TYPE_ID = 'pipedrive:deal';
export const PIPEDRIVE_DEAL_DISPLAY_NAME = 'Deal';
export const PIPEDRIVE_PERSON_TYPE_ID = 'pipedrive:person';
export const PIPEDRIVE_PERSON_DISPLAY_NAME = 'Person';
export const PIPEDRIVE_ORGANIZATION_TYPE_ID = 'pipedrive:organization';
export const PIPEDRIVE_ORGANIZATION_DISPLAY_NAME = 'Organization';

// Root collections: Title Case and plural, distinct from the type each yields.
export const PIPEDRIVE_DEALS_COLLECTION = 'Deals';
export const PIPEDRIVE_PERSONS_COLLECTION = 'Persons';
export const PIPEDRIVE_ORGANIZATIONS_COLLECTION = 'Organizations';

// Edges below the root: read id (private) and the natural name authors write.
export const PIPEDRIVE_PERSON_EDGE = 'person_edge';
export const PIPEDRIVE_PERSON_EDGE_NAME = 'Person';
export const PIPEDRIVE_ORGANIZATION_EDGE = 'organization_edge';
export const PIPEDRIVE_ORGANIZATION_EDGE_NAME = 'Organization';

export const PIPEDRIVE_DEAL_STATUSES = ['open', 'won', 'lost', 'deleted'] as const;

/** An email or phone entry of a person, as Pipedrive keeps them. */
export interface PipedriveContactEntry {
  value: string;
  primary: boolean;
  label: string | null;
}

// Payloads: flat field bags keyed by field id. The ids of linked records
// (`person_id`, `org_id`) ride along for the edges and are fields too, so a
// program may read them, but it walks the edge instead.

export interface PipedriveDealPayload {
  id: string;
  title: string | null;
  value: number | null;
  currency: string | null;
  status: string | null;
  stage_id: number | null;
  pipeline_id: number | null;
  owner_id: number | null;
  probability: number | null;
  expected_close_date: string | null;
  add_time: string | null;
  update_time: string | null;
  close_time: string | null;
  won_time: string | null;
  lost_time: string | null;
  lost_reason: string | null;
  is_archived: boolean | null;
  /** The person's id, followed by `Person`. */
  person_id: string | null;
  /** The organization's id, followed by `Organization`. */
  org_id: string | null;
}

export interface PipedrivePersonPayload {
  id: string;
  name: string | null;
  first_name: string | null;
  last_name: string | null;
  /** The primary email, or the first when none is marked primary. */
  email: string | null;
  emails: PipedriveContactEntry[];
  /** The primary phone, or the first when none is marked primary. */
  phone: string | null;
  phones: PipedriveContactEntry[];
  job_title: string | null;
  owner_id: number | null;
  add_time: string | null;
  update_time: string | null;
  /** The organization's id, followed by `Organization`. */
  org_id: string | null;
}

export interface PipedriveOrganizationPayload {
  id: string;
  name: string | null;
  website: string | null;
  address: string | null;
  owner_id: number | null;
  add_time: string | null;
  update_time: string | null;
}
