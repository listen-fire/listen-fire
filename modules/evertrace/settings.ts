// The numbers an install may change about how Evertrace is read: pages of the
// List Entries poll, and how a request that is rate limited is waited out.
// They are read from the install's settings once per call; a value that cannot
// be read fails the call naming the setting, and is never replaced by the
// default.

import type { AdapterModuleDefinition } from 'module-kit/define';

/** A page holds up to 100 entries, so one poll delivers up to about 2,000 new entries of a list before it carries on at the next poll. */
export const EVERTRACE_LIST_PAGES_DEFAULT = 20;

/** The most all waiting on one request may add up to, in seconds; a longer ask from Evertrace fails the call. */
export const EVERTRACE_RETRY_BUDGET_SECONDS_DEFAULT = 60;
/** The wait before a rate limited request is sent again when Evertrace names none, in seconds. */
export const EVERTRACE_RATE_LIMIT_WAIT_SECONDS_DEFAULT = 2;

export interface EvertraceSettings {
  /** The most pages of one list's entries one poll delivers from (finding where to read is counted apart). */
  listPages: number;
  /** `retry_budget_seconds`: the most waiting over one request's tries. */
  retryBudgetSeconds: number;
  /** `rate_limit_wait_seconds`: the wait after a 429 that names no Retry-After. */
  rateLimitWaitSeconds: number;
}

export const EVERTRACE_DEFAULT_SETTINGS: EvertraceSettings = {
  listPages: EVERTRACE_LIST_PAGES_DEFAULT,
  retryBudgetSeconds: EVERTRACE_RETRY_BUDGET_SECONDS_DEFAULT,
  rateLimitWaitSeconds: EVERTRACE_RATE_LIMIT_WAIT_SECONDS_DEFAULT,
};

const RETRY_BUDGET_LEAST = 1;
const RETRY_BUDGET_MOST = 900;
const RATE_LIMIT_WAIT_LEAST = 1;
const RATE_LIMIT_WAIT_MOST = 300;

export const EVERTRACE_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  {
    name: 'list_pages',
    label: `The most pages of one list's entries one poll delivers from, 100 entries or fewer each; the rest is read at the next poll (${EVERTRACE_LIST_PAGES_DEFAULT})`,
    optional: true,
  },
  {
    name: 'retry_budget_seconds',
    label: `The most seconds all the waiting on one request may add up to before the call fails, ${RETRY_BUDGET_LEAST} to ${RETRY_BUDGET_MOST} (${EVERTRACE_RETRY_BUDGET_SECONDS_DEFAULT})`,
    optional: true,
  },
  {
    name: 'rate_limit_wait_seconds',
    label: `The seconds a request waits after a rate limit that names no Retry-After, ${RATE_LIMIT_WAIT_LEAST} to ${RATE_LIMIT_WAIT_MOST} (${EVERTRACE_RATE_LIMIT_WAIT_SECONDS_DEFAULT})`,
    optional: true,
  },
];

export function evertraceSettingsFrom(settings: Readonly<Record<string, string | undefined>>): EvertraceSettings {
  const whole = (name: string, fallback: number, range: { least: number; most?: number }): number => {
    const raw = settings[name];
    if (raw === undefined) return fallback;
    const value = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
    if (!Number.isSafeInteger(value) || value < range.least || (range.most !== undefined && value > range.most)) {
      const wanted = range.most === undefined ? `a whole number of at least ${range.least}` : `a whole number from ${range.least} to ${range.most}`;
      throw new Error(`Evertrace setting ${name}: ${wanted} (default ${fallback}), got ${JSON.stringify(raw)}`);
    }
    return value;
  };
  return {
    listPages: whole('list_pages', EVERTRACE_LIST_PAGES_DEFAULT, { least: 1 }),
    retryBudgetSeconds: whole('retry_budget_seconds', EVERTRACE_RETRY_BUDGET_SECONDS_DEFAULT, { least: RETRY_BUDGET_LEAST, most: RETRY_BUDGET_MOST }),
    rateLimitWaitSeconds: whole('rate_limit_wait_seconds', EVERTRACE_RATE_LIMIT_WAIT_SECONDS_DEFAULT, { least: RATE_LIMIT_WAIT_LEAST, most: RATE_LIMIT_WAIT_MOST }),
  };
}
