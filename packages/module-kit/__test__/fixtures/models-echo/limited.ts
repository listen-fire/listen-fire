// models-echo's answer under a scoped name, for the host's tests that a models
// call is held to the limits its module declares: `limited_component.ts`
// declares one call at a time for each credential, `unlimited_component.ts`
// declares none. A call with a `fetch` url fetches it, so a slow fake makes a
// slow call.

import type { WireDeclaredLimitShape } from 'engine-contracts';
import type { WireSlotManifestShape } from 'engine-contracts/slots';

import { componentRole } from '../../../component/role_entry';
import { answer } from './models_echo';

export function echoDeclaring(limits: WireDeclaredLimitShape[]): { handle(envelope: string): Promise<string> } {
  const manifest: WireSlotManifestShape & { limits: WireDeclaredLimitShape[] } = {
    protocolVersion: 2,
    name: '@acme/echo',
    kind: 'core',
    slot: 'models',
    methods: ['models.call'],
    limits,
  };
  return componentRole({ manifest, answer });
}
