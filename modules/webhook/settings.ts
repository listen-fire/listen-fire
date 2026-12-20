import type { AdapterModuleDefinition } from 'module-kit/define';

import { STRIPE_TOLERANCE_SECONDS } from './signing';

/** `signature_max_age_seconds`: how old a Stripe style delivery's signed time may be (300). */
export const DEFAULT_SIGNATURE_MAX_AGE_SECONDS = STRIPE_TOLERANCE_SECONDS;

/** The settings an install may give, all optional. */
export const WEBHOOK_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  { name: 'signature_max_age_seconds', label: `Seconds old a stripe signed delivery's time may be (${DEFAULT_SIGNATURE_MAX_AGE_SECONDS})`, optional: true },
];

/** The limit from an install's settings. A value that is not a whole number of at least 1 throws, naming the setting: it is never replaced by the default. */
export function signatureMaxAgeFrom(settings: Readonly<Record<string, string | undefined>>): number {
  const raw = settings['signature_max_age_seconds'];
  if (raw === undefined) return DEFAULT_SIGNATURE_MAX_AGE_SECONDS;
  const seconds = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(seconds) || seconds < 1) {
    throw new Error(`@lf/webhook: the setting signature_max_age_seconds must be a whole number of seconds, at least 1; it is ${JSON.stringify(raw)}.`);
  }
  return seconds;
}
