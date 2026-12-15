// models=@lf/gemini as a WebAssembly component: `node build.mjs` makes it
// models-gemini.wasm. The globals go in first, before the module's own
// imports load. The vendor is reached through the component's `fetch`, at the
// host's base URL when it lends one.

import '@listen-fire/module-kit/component/install';

import { baseUrlOverride } from 'lf:module/host@0.1.0';
import { componentRole } from '@listen-fire/module-kit/component/role_entry';

import { BEHAVIOUR_BACKOFF, REQUEST_TIMEOUT_MS } from './gemini';
import { MANIFEST, modelsAnswer } from './models';

const DEFAULT_BASE_URL = 'https://generativelanguage.googleapis.com';

export const models = componentRole({
  manifest: MANIFEST,
  answer: modelsAnswer(() => ({
    fetch: (url, init) => fetch(url, init),
    baseUrl: baseUrlOverride() ?? DEFAULT_BASE_URL,
    backoff: BEHAVIOUR_BACKOFF,
    sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
    requestTimeoutMs: REQUEST_TIMEOUT_MS,
    now: () => Date.now(),
  })),
});
