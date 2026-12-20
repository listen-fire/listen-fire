// The Resend credential: the API key every received message is fetched with,
// and where Resend's API is. Read per call, from the connection's credential
// and nothing else: a credential edited between calls is seen by the next one.

import type { LentFiles, ModuleContext } from 'module-kit/define';
import { retryingFetch } from 'module-kit/retry_fetch';
import type { WireCredentialDeclarationShape } from 'engine-contracts';

import { DEFAULT_API_BASE_URL, attachmentPagesFrom, maxAttachmentsFrom, readRetryMsFrom } from './api';

export const RESEND_CREDENTIAL: WireCredentialDeclarationShape = {
  name: 'resend',
  kind: 'static',
  fields: [
    { name: 'apiKey', label: 'Resend API key (re_…), with access to received emails' },
    { name: 'baseUrl', label: 'Resend API base URL (empty for Resend’s own)', secret: false, optional: true },
  ],
};

/** What reaching Resend takes, for one call. */
export interface ResendAccess {
  fetch: typeof fetch;
  /** Absent when the credential holds none: each use refuses by name. */
  apiKey?: string;
  baseUrl: string;
  /** The install's `max_attachments_per_email`. */
  maxAttachments: number;
  /** The install's `attachment_pages`. */
  attachmentPages: number;
}

/** Every request is a read, so each is sent again after a slow down, a server error or a lost answer. The requests of one call share one budget of waiting, so a call is held no longer than it. */
function retryingWithin(base: typeof fetch, budgetMs: number): typeof fetch {
  let waitedMs = 0;
  return (input, init) => retryingFetch(base, { budgetMs: budgetMs - waitedMs, onRetry: (retry) => {
      waitedMs += retry.waitMs;
    } })(input, init);
}

/** A blank field is an absent one: a connect form stores what was left empty. */
function present(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() !== '' ? value : undefined;
}

/** The connection's key and API, from the module context. No readable
 *  credential is no key. `ctx.config.baseUrlOverride` (the dev loop's fake)
 *  wins over the credential's `baseUrl`. */
export async function resendAccessFrom(ctx: ModuleContext<LentFiles>): Promise<ResendAccess> {
  let fields: Record<string, unknown>;
  try {
    fields = { ...(await ctx.credential.fields()) };
  } catch {
    fields = {};
  }
  const apiKey = present(fields['apiKey']);
  return {
    fetch: retryingWithin(ctx.fetch, readRetryMsFrom(ctx.config.constructionArgs)),
    ...(apiKey !== undefined ? { apiKey } : {}),
    baseUrl: ctx.config.baseUrlOverride ?? present(fields['baseUrl']) ?? DEFAULT_API_BASE_URL,
    maxAttachments: maxAttachmentsFrom(ctx.config.constructionArgs),
    attachmentPages: attachmentPagesFrom(ctx.config.constructionArgs),
  };
}

/** The key, or a refusal that says what it was wanted for. */
export function resendApiKey(access: ResendAccess, wantedFor: string): string {
  if (access.apiKey === undefined) {
    throw new Error(`resend: the credential holds no Resend API key (apiKey), and ${wantedFor}`);
  }
  return access.apiKey;
}
