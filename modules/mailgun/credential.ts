// The Mailgun credential: what fetching a stored attachment takes. Receiving
// takes none of it: the door's secret is the webhook signing key, given to
// `listen-fire connect --webhook-secret`. So both fields are optional, and an
// attachment's bytes are refused by name when one is missing. Read per call,
// from the connection's credential and nothing else.

import type { LentFiles, ModuleContext } from 'module-kit/define';
import { retryingFetch } from 'module-kit/retry_fetch';
import type { WireCredentialDeclarationShape } from 'engine-contracts';

export const MAILGUN_CREDENTIAL: WireCredentialDeclarationShape = {
  name: 'mailgun',
  kind: 'static',
  fields: [
    { name: 'apiKey', label: 'Mailgun API key, to read attachments (empty if the program reads none)', optional: true },
    { name: 'sendingDomain', label: 'The Mailgun domain mail is received on (an attachment stored under any other is refused)', secret: false, optional: true },
  ],
};

/** What reaching Mailgun's stored attachments takes, for one call. */
export interface MailgunAccess {
  fetch: typeof fetch;
  apiKey?: string;
  /** The verified Mailgun domain; a storage URL under any other is refused. */
  sendingDomain?: string;
  /** The base address a user lent this module (a fake on loopback, in the dev loop): its origin takes the key over any scheme, like a Mailgun storage host. */
  baseUrl?: string;
}

/** A blank field is an absent one: a connect form stores what was left empty. */
function present(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() !== '' ? value : undefined;
}

/** The connection's key and domain, from the module context. No readable
 *  credential is neither. */
export async function mailgunAccessFrom(ctx: ModuleContext<LentFiles>): Promise<MailgunAccess> {
  let fields: Record<string, unknown>;
  try {
    fields = { ...(await ctx.credential.fields()) };
  } catch {
    fields = {};
  }
  const apiKey = present(fields['apiKey']);
  const sendingDomain = present(fields['sendingDomain']);
  return {
    // An attachment's download is a read: sent again after a slow down, a server error or a lost answer.
    fetch: retryingFetch(ctx.fetch),
    ...(apiKey !== undefined ? { apiKey } : {}),
    ...(sendingDomain !== undefined ? { sendingDomain } : {}),
    ...(ctx.config.baseUrlOverride !== undefined ? { baseUrl: ctx.config.baseUrlOverride } : {}),
  };
}
