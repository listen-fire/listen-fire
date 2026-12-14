import '../../../../module-kit/component/install';

import { log } from 'lf:module/host@0.1.0';

import { componentScopedAdapter } from '../../../../module-kit/component_entry';
import { awaiterModule } from './awaiter';

export const scopedAdapter = componentScopedAdapter(awaiterModule, { log });
