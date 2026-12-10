// First, so that the module kit's code finds the globals it needs as it loads.
import '@listen-fire/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { META_RECORD_TYPE, makeStablePosition, type GetRelatedInput, type SchemaTypeDescriptor } from '@listen-fire/engine-contracts';
import { CredentialRefusedError } from '@listen-fire/module-kit/adapter_protocol';
import { BaseAdapter } from '@listen-fire/module-kit/adapter/base';
import { componentAdapter } from '@listen-fire/module-kit/component_entry';
import { defineModule, type ModuleContext } from '@listen-fire/module-kit/define';
import { retryingFetch } from '@listen-fire/module-kit/retry_fetch';

class Weather extends BaseAdapter {
  readonly adapterType = 'weather';
  readonly supportedTriggers = [];

  constructor(private readonly ctx: ModuleContext) {
    super();
  }

  async listEntryPoints() {
    return [{ typeId: 'City', displayName: 'City', collectionName: 'Cities', readable: true, writable: false }];
  }

  async describe(typeId: string): Promise<SchemaTypeDescriptor | null> {
    if (typeId === META_RECORD_TYPE) {
      return { typeId, displayName: 'Weather', fields: [], references: [{ fieldId: 'Cities', name: 'Cities', targetTypeId: 'City', cardinality: 'many', direction: 'outgoing' }] };
    }
    if (typeId !== 'City') return null;
    return {
      typeId,
      displayName: 'City',
      references: [],
      fields: [
        { fieldId: 'name', displayName: 'Name', kind: 'string', required: true, writable: false },
        { fieldId: 'temperature', displayName: 'Temperature', kind: 'number', required: true, writable: false },
      ],
    };
  }

  async getRelated(input: GetRelatedInput) {
    if (input.position.recordType !== META_RECORD_TYPE || input.fieldId !== 'Cities') return [];
    const { token } = await this.ctx.credential.fields();
    const send = retryingFetch(this.ctx.fetch);
    const base = this.ctx.config.baseUrlOverride ?? 'https://api.weather.example/v1';
    const cities = [];
    let next = '';
    do {
      const answer = await send(`${base}/cities?page=${next}`, { headers: { Authorization: `Bearer ${token}` } });
      if (answer.status === 401) throw new CredentialRefusedError('The weather service refused the token.');
      if (!answer.ok) throw new Error(`The weather service answered ${answer.status}.`);
      const body = await answer.json();
      cities.push(...body.cities);
      next = body.next;
    } while (next);
    return cities.map((city) => ({ position: makeStablePosition({ adapterType: 'weather', recordType: 'City', recordId: city.name, data: city }) }));
  }
}

const weather = defineModule({
  kind: 'adapter',
  name: '@acme/weather',
  manifest: { adapterType: 'weather', displayName: 'Weather', supportedTriggers: [], methods: ['listEntryPoints', 'describe', 'getFieldValue', 'getRelated'] },
  credentials: [{ name: 'weather', kind: 'static', fields: [{ name: 'token' }] }],
  create: (ctx) => new Weather(ctx),
});

export const adapter = componentAdapter(weather, { log, baseUrlOverride });
