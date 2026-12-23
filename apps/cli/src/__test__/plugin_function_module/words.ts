// `@acme/words` for the plugin_as_function test: `initials(name; separator?)`,
// `stamp(; separator?)` and `ping()`.
// Each request's config is appended to `asked.jsonl` beside this file, so a
// test reads exactly what the host sent.

const wordsFs = require('node:fs');
const wordsPath = require('node:path');

module.exports = {
  kind: 'plugin',
  name: '@acme/words',
  credentials: [],
  plugins: [
    {
      priced: false,
      signature: {
        name: 'initials',
        description: 'The initials of a name, joined by the separator when one is given.',
        params: [
          { name: 'name', type: { kind: 'string' }, required: true },
          { name: 'separator', type: { kind: 'string' }, required: false },
        ],
        dataDependency: 'none',
        additions: {},
        effects: {},
        output: { kind: 'value', type: { kind: 'string' } },
      },
    },
    {
      priced: false,
      signature: {
        name: 'stamp',
        description: 'Answers "stamp" and the separator when one is given; every input may be left out.',
        params: [{ name: 'separator', type: { kind: 'string' }, required: false }],
        dataDependency: 'none',
        additions: {},
        effects: {},
        output: { kind: 'value', type: { kind: 'string' } },
      },
    },
    {
      priced: false,
      signature: {
        name: 'ping',
        description: 'Answers "pong"; takes nothing, so it can stand as an arm of all.',
        params: [],
        dataDependency: 'none',
        additions: {},
        effects: {},
        output: { kind: 'value', type: { kind: 'string' } },
      },
    },
  ],
  create: () => ({
    invokePlugin: async ({ name: plugin, config }: { name: string; config: Record<string, unknown> }) => {
      wordsFs.appendFileSync(wordsPath.join(__dirname, 'asked.jsonl'), `${JSON.stringify(config)}\n`);
      if (plugin.endsWith('ping')) return { text: 'pong' };
      if (plugin.endsWith('stamp')) return { text: `stamp${typeof config.separator === 'string' ? config.separator : ''}` };
      const name = typeof config.name === 'string' ? config.name : '';
      const separator = typeof config.separator === 'string' ? config.separator : '';
      const initials = name
        .split(/\s+/)
        .filter(Boolean)
        .map((word) => word[0].toUpperCase())
        .join(separator);
      return { text: initials };
    },
  }),
};
