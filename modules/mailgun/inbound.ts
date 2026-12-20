// Mailgun checks its own inbound requests (`inbound.scheme: module`): one door
// per connection, which Mailgun's route forwards each message to as a form
// post. The key it is signed with is the connection's secret (listen-fire:
// the webhook signing key given to `listen-fire connect --webhook-secret`).
//
// The answers: no secret 401; a bad signature or a post that is not a message
// 406 (a code Mailgun does not retry); so is a signed time further than
// `signature_max_age_seconds` from the clock, either way. Each message arrives on the
// connection's `Emails` with the plus-suffix it was sent to as its `Key`; the
// host fires the listens whose `e.Key` it is.

import { accepted, inboundRequest, refused, reply } from 'module-kit/inbound';

import type { InboundCheck, InboundCheckInput } from 'movement-engine/public/adapter';

import { emailArrival } from './adapter';
import { inlineFilesRefusal, INLINE_FILES_REFUSAL, isMultipartPost, mailgunEmailIdentity, mailgunSignatureVerifies, normaliseInboundEmailPayload, readMailgunSignature, signatureAgeRefusal, withoutMailgunSigning } from './form';

/** What checking takes besides the request: the clock and the limit, read per call. */
export interface MailgunInboundSources {
  nowSeconds(): number;
  /** The install's `signature_max_age_seconds`; throws, naming it, when the setting is bad. */
  maxAgeSeconds(): number;
  /** The install's `body_text_characters`; throws, naming it, when the setting is bad. */
  bodyTextCharacters(): number;
}

/** One request at Mailgun's door. */
export function checkMailgunInbound(input: InboundCheckInput, sources: MailgunInboundSources): InboundCheck {
  const request = inboundRequest(input);
  if (request.method !== 'POST') return refused(405);
  // A forward route posts its files as multipart parts: they cannot be read as a form, signature and all.
  if (isMultipartPost(request.header('content-type'))) return reply(406, { text: INLINE_FILES_REFUSAL });
  const form = request.form();
  const signed = readMailgunSignature(form);
  if (signed === null) return refused(406);
  // A replayed request is the host's own capture, signed long ago: the host vouches for it, so it has no age to check either.
  if (!request.replayed) {
    if (request.secret === undefined) return refused(401);
    // 406 rather than 401: Mailgun retries hard on anything it reads as
    // transient, and a bad signature will never become good.
    if (!mailgunSignatureVerifies(signed, request.secret)) return refused(406);
    // After the signature, so an unsigned post learns nothing of the clock. Same final status.
    const tooFar = signatureAgeRefusal(signed.timestamp, { nowSeconds: sources.nowSeconds(), maxAgeSeconds: sources.maxAgeSeconds() });
    if (tooFar !== undefined) return reply(406, { text: tooFar });
  }
  const filesRefusal = inlineFilesRefusal(form);
  if (filesRefusal !== undefined) return reply(406, { text: filesRefusal });
  const payload = normaliseInboundEmailPayload(withoutMailgunSigning(form));
  return accepted([], { arrivals: [emailArrival(payload, { identityOf: mailgunEmailIdentity(payload), bodyTextCharacters: sources.bodyTextCharacters() })] });
}
