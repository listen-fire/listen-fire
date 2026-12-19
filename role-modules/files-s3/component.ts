// files=@lf/s3 as a WebAssembly component: `node build.mjs` makes it
// files-s3.wasm. The globals go in first, before the module's own imports
// load. The store is reached through the component's `fetch`, at the host's
// base URL when it lends one.

import '@listen-fire/module-kit/component/install';

import { baseUrlOverride } from 'lf:module/host@0.1.0';
import { componentRole } from '@listen-fire/module-kit/component/role_entry';

import { checkInstall, filesAnswer, MANIFEST, sentWithoutAnswer } from './s3';

const role = componentRole({
  manifest: MANIFEST,
  checkSettings: checkInstall,
  answer: filesAnswer(() => ({
    fetch: (url, init) => fetch(url, init),
    baseUrl: baseUrlOverride() ?? undefined,
    now: () => Date.now(),
  })),
});

export const files = {
  async handle(envelope: string): Promise<string> {
    const answered = await role.handle(envelope);
    // A put that was sent and never answered is raised as a fault, not answered as a refusal: the host
    // forgets the row of a file whose put the module answered a failure for, and keeps the row of one
    // that may be in the bucket, so `listen-fire files collect` can delete it.
    const lost = sentWithoutAnswer(answered);
    if (lost !== undefined) throw new Error(lost);
    return answered;
  },
};
