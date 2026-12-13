// Mailgun checks its own inbound requests (`inbound.scheme: module`): one door
// per connection, which Mailgun's route forwards each message to as a form
// post. The key it is signed with is the connection's secret (listen-fire:
// the webhook signing key given to `listen-fire connect --webhook-secret`).
//
// The answers: no secret 401; a bad signature or a post that is not a message
// 406 (a code Mailgun does not retry). Each message arrives on the
// connection's `Emails` with the plus-suffix it was sent to as its `Key`; the
// host fires the listens whose `e.Key` it is.

import { accepted, inboundRequest, refused } from 'module-kit/inbound';

import type { InboundCheck, InboundCheckInput } from 'movement-engine/public/adapter';

import { emailArrival } from './adapter';
import { mailgunSignatureVerifies, normaliseInboundEmailPayload, readMailgunSignature, withoutMailgunSigning } from './form';

/** One request at Mailgun's door. */
export function checkMailgunInbound(input: InboundCheckInput): InboundCheck {
  const request = inboundRequest(input);
  if (request.method !== 'POST') return refused(405);
  const form = request.form();
  const signed = readMailgunSignature(form);
  if (signed === null) return refused(406);
  // A replayed request is the host's own capture: the host vouches for it.
  if (!request.replayed) {
    if (request.secret === undefined) return refused(401);
    // 406 rather than 401: Mailgun retries hard on anything it reads as
    // transient, and a bad signature will never become good.
    if (!mailgunSignatureVerifies(signed, request.secret)) return refused(406);
  }
  return accepted([], { arrivals: [emailArrival(normaliseInboundEmailPayload(withoutMailgunSigning(form)), signed.token || undefined)] });
}
