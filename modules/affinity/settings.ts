import type { AdapterModuleDefinition } from 'module-kit/define';

/** `judge_candidates`: the most near records one fuzzy write sends to the judge (10). */
export const DEFAULT_JUDGE_CANDIDATES = 10;

/** The settings an install may give, all optional. */
export const AFFINITY_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  { name: 'judge_candidates', label: `Most candidates sent to the judge (${DEFAULT_JUDGE_CANDIDATES})`, optional: true },
];

/** The limit from an install's settings. A value that is not a whole number of at least 1 throws, naming the setting: it is never replaced by the default. */
export function judgeCandidatesFrom(settings: Readonly<Record<string, string | undefined>>): number {
  const raw = settings['judge_candidates'];
  if (raw === undefined) return DEFAULT_JUDGE_CANDIDATES;
  const count = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(count) || count < 1) {
    throw new Error(`@lf/affinity: the setting judge_candidates must be a whole number, at least 1; it is ${JSON.stringify(raw)}.`);
  }
  return count;
}
