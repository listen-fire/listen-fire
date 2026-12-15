// judge=@lf/model as a WebAssembly component: `node build.mjs` makes it
// judge-model.wasm. The globals go in first, before the module's own imports
// load. Its model calls go to the host's models role through
// `lf:module/host-models`; it reaches nothing else.

import '@listen-fire/module-kit/component/install';

import { componentModels } from '@listen-fire/module-kit/component/host_models';
import { componentRole } from '@listen-fire/module-kit/component/role_entry';

import { MANIFEST, judgeAnswer } from './judge_role';

export const judge = componentRole({ manifest: MANIFEST, answer: judgeAnswer(componentModels) });
