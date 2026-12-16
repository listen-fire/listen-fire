import '../../../component/install';

import { log } from 'lf:module/host@0.1.0';

import type { CallCtx } from '../../../component/state';
import { componentScopedAdapter } from '../../../component_entry';
import { filekeeperModule, lend } from './filekeeper';

const inner = componentScopedAdapter(filekeeperModule, { log });

// The module's methods reach the call's handle through `lend`: one call at a time is all the tests make.
export const scopedAdapter = {
  handle(cx: CallCtx, tenant: string, envelope: string): Promise<string> {
    lend(cx);
    return inner.handle(cx, tenant, envelope);
  },
};
