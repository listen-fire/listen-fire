import '../../../component/install';

import { log } from 'lf:module/host@0.1.0';

import type { CallCtx } from '../../../component/state';
import { componentScopedAdapter } from '../../../component_entry';
import { filekeeperModule, lend, resolveFileRef } from './filekeeper';

const inner = componentScopedAdapter(filekeeperModule, { log });

// The module's methods reach the call's handle through `lend`: one call at a time is all the tests make.
export const scopedAdapter = {
  async handle(cx: CallCtx, tenant: string, envelope: string): Promise<string> {
    lend(cx);
    const request: unknown = JSON.parse(envelope);
    // The tenant the host told it, for the tests that pin which one a command tells.
    log('info', `filekeeper told=${tenant}`);
    if (typeof request === 'object' && request !== null && Reflect.get(request, 'method') === 'resolveFileRef') {
      const answered = await resolveFileRef(Reflect.get(Reflect.get(request, 'params'), 'ref'));
      return JSON.stringify('error' in answered ? { ok: false, error: { code: 'adapter_error', message: answered.error, retryable: false } } : { ok: true, result: answered });
    }
    return inner.handle(cx, tenant, envelope);
  },
};
