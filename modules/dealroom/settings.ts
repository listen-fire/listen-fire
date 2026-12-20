// The numbers of Dealroom an install may change: how many pages a poll reads,
// how long a request waits between its tries, and the gap between requests.
// They are read from the install's settings when a call makes its client; a
// value that is not a whole number in its range fails by the setting's name and
// is never replaced by the default.

import type { AdapterModuleDefinition } from 'module-kit/define';

export interface DealroomSettings {
  /** `poll_pages`: pages of 100 rounds one poll tick reads. */
  pollPages: number;
  /** `retry_budget_seconds`: the most waiting over one request's tries. */
  retryBudgetSeconds: number;
  /** `rate_limit_wait_seconds`: the wait after a 429 that names no Retry-After. */
  rateLimitWaitSeconds: number;
  /** `request_interval_ms`: the gap kept between requests of one key. */
  requestIntervalMs: number;
}

export const DEFAULT_DEALROOM_SETTINGS: DealroomSettings = {
  pollPages: 20,
  retryBudgetSeconds: 90,
  rateLimitWaitSeconds: 1,
  requestIntervalMs: 250,
};

/** The range of each setting, said once: the error text and the label read from it. */
const RANGES = {
  poll_pages: { least: 1, most: 100, what: 'The most pages of 100 funding rounds one poll reads; the rest is read on the next poll' },
  retry_budget_seconds: { least: 1, most: 900, what: 'The most seconds all the waiting on one request may add up to before the call fails' },
  rate_limit_wait_seconds: { least: 1, most: 300, what: 'The seconds a request waits after a rate limit that names no Retry-After' },
  request_interval_ms: { least: 0, most: 60_000, what: 'The milliseconds kept between two requests of one key; Dealroom allows five a second' },
} as const;

type SettingName = keyof typeof RANGES;

const FALLBACKS: Record<SettingName, number> = {
  poll_pages: DEFAULT_DEALROOM_SETTINGS.pollPages,
  retry_budget_seconds: DEFAULT_DEALROOM_SETTINGS.retryBudgetSeconds,
  rate_limit_wait_seconds: DEFAULT_DEALROOM_SETTINGS.rateLimitWaitSeconds,
  request_interval_ms: DEFAULT_DEALROOM_SETTINGS.requestIntervalMs,
};

export const DEALROOM_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = (Object.keys(RANGES) as SettingName[]).map((name) => ({
  name,
  label: `${RANGES[name].what}, ${RANGES[name].least} to ${RANGES[name].most} (${FALLBACKS[name]})`,
  optional: true,
}));

export function dealroomSettingsFrom(settings: Readonly<Record<string, string | undefined>>): DealroomSettings {
  const whole = (name: SettingName): number => {
    const raw = settings[name];
    if (raw === undefined) return FALLBACKS[name];
    const { least, most } = RANGES[name];
    const value = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
    if (!Number.isSafeInteger(value) || value < least || value > most) {
      throw new Error(`Dealroom setting ${name}: a whole number from ${least} to ${most} (default ${FALLBACKS[name]}), got ${JSON.stringify(raw)}`);
    }
    return value;
  };
  return {
    pollPages: whole('poll_pages'),
    retryBudgetSeconds: whole('retry_budget_seconds'),
    rateLimitWaitSeconds: whole('rate_limit_wait_seconds'),
    requestIntervalMs: whole('request_interval_ms'),
  };
}
