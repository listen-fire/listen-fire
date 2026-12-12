import '../../../component/install';

import { log } from 'lf:module/host@0.1.0';

import { componentScopedAdapter } from '../../../component_entry';
import { keeperModule } from './keeper';

export const scopedAdapter = componentScopedAdapter(keeperModule, { log });
