// `@lf/gmail` on a Node host: the module of `gmail_module.ts`, with the rest of
// the package's exports.

import { defineGmailModule } from './gmail_module';

export const gmailModule = defineGmailModule();

export default gmailModule;

export * from './adapter';
export * from './api_client';
export * from './attachments';
export * from './gmail_module';
export * from './compose';
export * from './credential';
export * from './filter';
export * from './html_text';
export * from './manifest';
export * from './label_names';
export * from './mime';
export * from './poll';
export * from './schema';
export * from './types';
export * from './write';
