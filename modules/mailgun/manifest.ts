// The Mailgun module's manifest: what the catalog, editor, checker and the
// authoring agent read about it without constructing the adapter.
// `EMAIL_MANIFEST` is the name the shared adapter (`adapter.ts`) reads its
// adapter type by.

import type { AdapterManifest } from 'movement-engine/public/adapter';

import { emailManifest } from './email_manifest';

export const MAILGUN_ADAPTER_TYPE = 'mailgun';

export const EMAIL_MANIFEST: AdapterManifest = emailManifest({ adapterType: MAILGUN_ADAPTER_TYPE, provider: 'Mailgun' });
