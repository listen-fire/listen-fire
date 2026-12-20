// The numbers of Airtable an install may change: how many webhook pages one
// ping drains, how a request is sent again, and how long the base and table
// names are kept. They are read from the install's settings when the client is
// made; a value that is not a whole number in its range fails by the setting's
// name and is never replaced by the default.

import type { AdapterModuleDefinition } from '@listen-fire/module-kit/define';

export interface AirtableSettings {
  /** `webhook_pages`: pages of a webhook's payload feed one ping drains. */
  webhookPages: number;
  /** `retry_attempts`: tries of one request in all. */
  retryAttempts: number;
  /** `retry_budget_seconds`: the most waiting over one request's tries. */
  retryBudgetSeconds: number;
  /** `schema_cache_seconds`: how long the tables of a base and the bases of a team are kept. */
  schemaCacheSeconds: number;
  /** `schema_reread_seconds`: how old the names a change carries may be before they are read again. */
  schemaRereadSeconds: number;
  /** `schema_evidence_reread_seconds`: how soon a cell or field the kept tables lack may send them to be read again. */
  schemaEvidenceRereadSeconds: number;
}

export const DEFAULT_AIRTABLE_SETTINGS: AirtableSettings = {
  webhookPages: 1000,
  retryAttempts: 5,
  retryBudgetSeconds: 45,
  schemaCacheSeconds: 600,
  schemaRereadSeconds: 60,
  schemaEvidenceRereadSeconds: 30,
};

/** The range of each setting, said once: the error text and the label read from it. */
const RANGES = {
  webhook_pages: { least: 1, most: 100_000 },
  retry_attempts: { least: 1, most: 20 },
  retry_budget_seconds: { least: 1, most: 600 },
  schema_cache_seconds: { least: 1, most: 86_400 },
  schema_reread_seconds: { least: 1, most: 3_600 },
  schema_evidence_reread_seconds: { least: 1, most: 3_600 },
} as const;

type SettingName = keyof typeof RANGES;

const label = (name: SettingName, what: string, fallback: number) => ({
  name,
  label: `${what}, ${RANGES[name].least} to ${RANGES[name].most} (${fallback})`,
  optional: true,
});

export const AIRTABLE_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  label('webhook_pages', 'The most pages of a webhook\'s changes one ping reads; the rest is read on the next ping', DEFAULT_AIRTABLE_SETTINGS.webhookPages),
  label('retry_attempts', 'How many times in all one request is tried when Airtable answers with a rate limit, a server error or the connection is lost', DEFAULT_AIRTABLE_SETTINGS.retryAttempts),
  label('retry_budget_seconds', 'The most seconds one request waits between its tries in all; a rate limit waits 30 seconds, so under 30 it is not waited out', DEFAULT_AIRTABLE_SETTINGS.retryBudgetSeconds),
  label('schema_cache_seconds', 'How long, in seconds, the tables of a base and the bases of a workspace are kept before they are read again', DEFAULT_AIRTABLE_SETTINGS.schemaCacheSeconds),
  label('schema_reread_seconds', 'How old, in seconds, the table and base names a change carries may be before they are read again', DEFAULT_AIRTABLE_SETTINGS.schemaRereadSeconds),
  label('schema_evidence_reread_seconds', 'How soon, in seconds, a change naming a field or table the kept tables lack may read them again', DEFAULT_AIRTABLE_SETTINGS.schemaEvidenceRereadSeconds),
];

export function airtableSettingsFrom(settings: Readonly<Record<string, string | undefined>>): AirtableSettings {
  const whole = (name: SettingName, fallback: number): number => {
    const raw = settings[name];
    if (raw === undefined) return fallback;
    const { least, most } = RANGES[name];
    const value = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
    if (!Number.isSafeInteger(value) || value < least || value > most) {
      throw new Error(`Airtable setting ${name}: a whole number from ${least} to ${most} (default ${fallback}), got ${JSON.stringify(raw)}`);
    }
    return value;
  };
  return {
    webhookPages: whole('webhook_pages', DEFAULT_AIRTABLE_SETTINGS.webhookPages),
    retryAttempts: whole('retry_attempts', DEFAULT_AIRTABLE_SETTINGS.retryAttempts),
    retryBudgetSeconds: whole('retry_budget_seconds', DEFAULT_AIRTABLE_SETTINGS.retryBudgetSeconds),
    schemaCacheSeconds: whole('schema_cache_seconds', DEFAULT_AIRTABLE_SETTINGS.schemaCacheSeconds),
    schemaRereadSeconds: whole('schema_reread_seconds', DEFAULT_AIRTABLE_SETTINGS.schemaRereadSeconds),
    schemaEvidenceRereadSeconds: whole('schema_evidence_reread_seconds', DEFAULT_AIRTABLE_SETTINGS.schemaEvidenceRereadSeconds),
  };
}
