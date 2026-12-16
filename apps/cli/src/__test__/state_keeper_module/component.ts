import '../../../../../packages/module-kit/component/install';

import { log } from 'lf:module/host@0.1.0';

import { componentScopedAdapter } from '../../../../../packages/module-kit/component_entry';
import { stateKeeperModule } from './module';

export const scopedAdapter = componentScopedAdapter(stateKeeperModule, { log });
