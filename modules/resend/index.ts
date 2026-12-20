// `@lf/resend`: inbound email through Resend as a module. Mail reaches a
// movement through the address the user set up at Resend, plus a key after a
// plus sign (`<box>+<key>@<domain>`). Resend posts a Svix signed notification
// to the connection's door; the module checks it, fetches the message with the
// connection's API key, and the message arrives on `Emails` with the same
// fields, edges and attachments `@lf/mailgun` gives.
//
// Everything the module needs is the connection's: the API key and base URL
// (`credential.ts`), the door's `whsec_` secret. It reads no environment.

import { defineResendModule } from './resend_module';

/** `@lf/resend` on a Node host: the module of `resend_module.ts`. Served as a Node process it moves no file bytes (the kit says so by name); built as a component it does. */
export const resendModule = defineResendModule();

export default resendModule;

export { ResendAdapter, defineResendModule } from './resend_module';
export * from './adapter';
export * from './address';
export * from './api';
export * from './attachments';
export * from './credential';
export * from './email_manifest';
export * from './inbound';
export * from './manifest';
export * from './svix';
export * from './types';
