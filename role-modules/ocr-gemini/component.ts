// ocr=@lf/gemini as a WebAssembly component: `node build.mjs` makes it
// ocr-gemini.wasm. The globals go in first, before the module's own imports load.
// The vendor is reached through each call's `ctx.fetch`, at the call's base URL
// when the host lends one.

import '@listen-fire/module-kit/component/install';

import { componentRole } from '@listen-fire/module-kit/component/role_entry';

import { BEHAVIOUR_BACKOFF } from './gemini_read';
import { checkInstall, MANIFEST, ocrAnswer } from './ocr';

const DEFAULT_BASE_URL = 'https://generativelanguage.googleapis.com';

export const ocr = componentRole({
  manifest: MANIFEST,
  checkSettings: checkInstall,
  answer: ocrAnswer((ctx) => ({
    fetch: ctx.fetch,
    baseUrl: ctx.config.baseUrlOverride ?? DEFAULT_BASE_URL,
    backoff: BEHAVIOUR_BACKOFF,
    sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
    now: () => Date.now(),
  })),
});
