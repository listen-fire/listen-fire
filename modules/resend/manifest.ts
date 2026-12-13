// The Resend module's manifest: what the catalog, editor, checker and the
// authoring agent read about it without constructing the adapter.
// `EMAIL_MANIFEST` is the name the shared adapter (`adapter.ts`) reads its
// adapter type by.

import type { AdapterManifest } from 'movement-engine/public/adapter';

import { emailManifest } from './email_manifest';

export const RESEND_ADAPTER_TYPE = 'resend';

export const EMAIL_MANIFEST: AdapterManifest = emailManifest({ adapterType: RESEND_ADAPTER_TYPE, provider: 'Resend' });
