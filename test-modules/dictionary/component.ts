// First, so that the module kit's code finds the globals it needs as it loads.
import '@listen-fire/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import type { PluginDeclaration } from '@listen-fire/engine-contracts';
import { CredentialRefusedError } from '@listen-fire/module-kit/adapter_protocol';
import { componentAdapter } from '@listen-fire/module-kit/component_entry';
import { defineModule } from '@listen-fire/module-kit/define';
import { retryingFetch } from '@listen-fire/module-kit/retry_fetch';

const define: PluginDeclaration = {
  priced: false,
  signature: {
    name: 'define',
    description: "A word's meaning, from the dictionary service.",
    params: [{ name: 'word', type: { kind: 'string' }, required: true, description: 'The word to look up.' }],
    dataDependency: 'none',
    additions: {},
    effects: {},
    output: { kind: 'value', type: { kind: 'string' }, description: 'What the word means.' },
  },
};

const countWords: PluginDeclaration = {
  priced: false,
  signature: {
    name: 'count-words',
    description: 'How many words a text has.',
    params: [{ name: 'text', type: { kind: 'string' }, required: true, description: 'The text to count.' }],
    dataDependency: 'none',
    additions: {},
    effects: {},
    output: { kind: 'value', type: { kind: 'number' }, description: 'How many words it has.' },
  },
};

const dictionary = defineModule({
  kind: 'plugin',
  name: '@acme/dictionary',
  credentials: [{ name: 'dictionary', kind: 'static', fields: [{ name: 'token' }] }],
  plugins: [define, countWords],
  create: (ctx) => ({
    async invokePlugin({ name, config }) {
      if (name === 'count-words' || name === 'count_words') {
        return { data: { value: String(config.text).split(/\s+/).filter(Boolean).length } };
      }
      const { token } = await ctx.credential.fields();
      const base = ctx.config.baseUrlOverride ?? 'https://api.dictionary.example/v1';
      const answer = await retryingFetch(ctx.fetch)(`${base}/words/${encodeURIComponent(String(config.word))}`, { headers: { Authorization: `Bearer ${token}` } });
      if (answer.status === 401) throw new CredentialRefusedError('The dictionary service refused the token.');
      if (answer.status === 404) throw new Error(`The dictionary has no word "${config.word}".`);
      if (!answer.ok) throw new Error(`The dictionary service answered ${answer.status}.`);
      const body = await answer.json();
      return { data: { value: body.meaning } };
    },
  }),
});

export const adapter = componentAdapter(dictionary, { log, baseUrlOverride });
