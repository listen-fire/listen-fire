import type { AdapterModuleDefinition } from 'module-kit/define';

/** `judge_candidates`: the most records one write's search for a match hands to the engine's judge (10). */
export const DEFAULT_JUDGE_CANDIDATES = 10;

/** `attribute_pages`: the most pages of 500 attributes one object or list is read in (20, so 10,000 attributes). */
export const DEFAULT_ATTRIBUTE_PAGES = 20;

/** The settings an install may give, all optional. */
export const ATTIO_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  { name: 'judge_candidates', label: `Most records one write's search for a match may find before the write refuses (${DEFAULT_JUDGE_CANDIDATES})`, optional: true },
  { name: 'attribute_pages', label: `Most pages of 500 attributes one object or list is read in (${DEFAULT_ATTRIBUTE_PAGES})`, optional: true },
];

/** A whole number setting of at least 1. A value that is not one throws, naming the setting: it is never replaced by the default. */
function wholeSetting(settings: Readonly<Record<string, string | undefined>>, { name, fallback }: { name: string; fallback: number }): number {
  const raw = settings[name];
  if (raw === undefined) return fallback;
  const count = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(count) || count < 1) {
    throw new Error(`@lf/attio: the setting ${name} must be a whole number, at least 1; it is ${JSON.stringify(raw)}.`);
  }
  return count;
}

export function judgeCandidatesFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'judge_candidates', fallback: DEFAULT_JUDGE_CANDIDATES });
}

export function attributePagesFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'attribute_pages', fallback: DEFAULT_ATTRIBUTE_PAGES });
}
