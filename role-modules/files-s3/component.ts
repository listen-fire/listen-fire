// files=@lf/s3 as a WebAssembly component: `node build.mjs` makes it
// files-s3.wasm. The globals go in first, before the module's own imports
// load. The store is reached through the component's `fetch`, at the host's
// base URL when it lends one.

import '@listen-fire/module-kit/component/install';

import { baseUrlOverride } from 'lf:module/host@0.1.0';
import { componentRole } from '@listen-fire/module-kit/component/role_entry';

import { checkInstall, filesAnswer, MANIFEST } from './s3';

// A put the store may hold is answered `may_have_stored`, never ended with a fault: a fault would end every
// other call running in this instance, every tenant's.
export const files = componentRole({
  manifest: MANIFEST,
  checkSettings: checkInstall,
  answer: filesAnswer(() => ({
    fetch: (url, init) => fetch(url, init),
    baseUrl: baseUrlOverride() ?? undefined,
    now: () => Date.now(),
    sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
  })),
});
