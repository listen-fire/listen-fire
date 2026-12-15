// judge=@lf/model as a WebAssembly component: `node build.mjs` makes it
// judge-model.wasm. The globals go in first, before the module's own imports
// load. Its model calls go to the host's models role through
// `lf:module/host-models`; it reaches nothing else.

import '@listen-fire/module-kit/component/install';

import { log } from 'lf:module/host@0.1.0';
import { componentModels } from '@listen-fire/module-kit/component/host_models';
import { componentRole } from '@listen-fire/module-kit/component/role_entry';
import { routeEngineLogsTo } from 'movement-engine/public/log';

import { MANIFEST, judgeAnswer } from './judge_role';

// The judge's rules log through the engine's logger, which writes to a stderr a component does not
// have: its lines go to the host's log instead.
routeEngineLogsTo(({ level, message, meta }) => log(level, Object.keys(meta).length === 0 ? message : `${message} ${JSON.stringify(meta)}`));

export const judge = componentRole({ manifest: MANIFEST, answer: judgeAnswer(componentModels) });
