import '../../../../../packages/module-kit/component/install';

import * as files from 'lf:module/call-files@0.1.0';
import { log } from 'lf:module/host@0.1.0';

import { componentScopedAdapter } from '../../../../../packages/module-kit/component_entry';
import { filesKeeperModule } from './module';

export const scopedAdapter = componentScopedAdapter(filesKeeperModule, { log, files });
