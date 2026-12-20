// `@lf/mailgun`: inbound email through Mailgun as a module. Mail reaches a
// movement through the address the user set up at Mailgun, plus a key after
// a plus sign (`<box>+<key>@<domain>`). Mailgun posts each message as a
// signed form to the connection's door, and it arrives on `Emails` with the
// same fields, edges and attachments `@lf/resend` gives.
//
// Everything the module needs is the connection's: the door's signing key,
// and for attachments the API key and sending domain (`credential.ts`). It
// reads no environment.

import { defineMailgunModule } from './mailgun_module';

/** `@lf/mailgun` on a Node host: the module of `mailgun_module.ts`. Served as a Node process it moves no file bytes (the kit says so by name); built as a component it does. */
export const mailgunModule = defineMailgunModule();

export default mailgunModule;

export { MailgunAdapter, defineMailgunModule } from './mailgun_module';
export * from './adapter';
export * from './address';
export * from './attachments';
export * from './credential';
export * from './email_manifest';
export * from './form';
export * from './inbound';
export * from './manifest';
export * from './types';
