// Resend checks its own inbound requests (`inbound.scheme: module`): one door
// per connection, which Resend posts its Svix signed webhook to. The key it is
// signed with is the connection's secret (listen-fire: the `whsec_` secret
// given to `listen-fire connect --webhook-secret`).
//
// The answers: no secret, or one that decodes to no bytes, 401; a bad, stale or unreadable delivery 406 (a code
// Resend does not retry); an event that is not mail arriving 200 with nothing
// run. Each message arrives on the connection's `Emails` with the plus-suffix
// it was sent to as its `Key`; the host fires the listens whose `e.Key` it is.

import { accepted, inboundRequest, refused } from 'module-kit/inbound';

import type { InboundCheck, InboundCheckInput } from 'movement-engine/public/adapter';

import { emailArrival } from './adapter';
import { RESEND_RECEIVED_EVENT_TYPE, fetchResendEmailPayload, readResendEnvelope } from './api';
import { resendApiKey, type ResendAccess } from './credential';
import { verifySvixSignature } from './svix';

/** What checking takes besides the request: the Resend API, read per call. */
export interface ResendInboundSources {
  access(): Promise<ResendAccess>;
  /** The install's `signature_max_age_seconds`; throws, naming it, when the setting is bad. */
  signatureMaxAgeSeconds(): number;
  /** The install's `body_text_characters`; throws, naming it, when the setting is bad. */
  bodyTextCharacters(): number;
}

/** One request at Resend's door. */
export async function checkResendInbound(input: InboundCheckInput, sources: ResendInboundSources): Promise<InboundCheck> {
  const request = inboundRequest(input);
  if (request.method !== 'POST') return refused(405);
  const body = request.text();
  // A replayed request is the host's own capture, signed (and stamped) long ago: the host vouches for it.
  if (!request.replayed) {
    if (request.secret === undefined) return refused(401);
    const verdict = verifySvixSignature({
      toleranceSeconds: sources.signatureMaxAgeSeconds(),
      secret: request.secret,
      headers: {
        id: request.header('svix-id') ?? '',
        timestamp: request.header('svix-timestamp') ?? '',
        signature: request.header('svix-signature') ?? '',
      },
      body,
    });
    if (verdict === 'no-key') return refused(401);
    if (verdict !== 'verified') return refused(406);
  }
  // Resend sends its whole event stream to one endpoint: anything that is not
  // mail arriving is acknowledged and ignored.
  const event: unknown = request.json();
  const type = event !== null && typeof event === 'object' && 'type' in event ? event.type : undefined;
  if (type !== RESEND_RECEIVED_EVENT_TYPE) return accepted([]);
  const envelope = readResendEnvelope(body);
  if (envelope === null) return refused(406);

  // The notification carries ids only: the message is fetched. A failure
  // throws, which the host answers 500, so Resend retries.
  const access = await sources.access();
  const apiKey = resendApiKey(access, 'a Resend notification carries only ids, and the message is fetched with it');
  const payload = await fetchResendEmailPayload({ apiKey, baseUrl: access.baseUrl, fetch: access.fetch, maxAttachments: access.maxAttachments, attachmentPages: access.attachmentPages }, envelope.email_id);
  return accepted([], { arrivals: [emailArrival(payload, { identityOf: envelope.email_id, bodyTextCharacters: sources.bodyTextCharacters() })] });
}
