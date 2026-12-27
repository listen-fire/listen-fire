// `@acme/counter` for the walk_head_calls test: `shout(name)` answers the name
// in capitals and costs a dollar. Each call's name is appended to
// `asked.jsonl` beside this file, so a test counts the calls.

const counterFs = require('node:fs');
const counterPath = require('node:path');

module.exports = {
  kind: 'plugin',
  name: '@acme/counter',
  credentials: [],
  plugins: [
    {
      priced: true,
      signature: {
        name: 'shout',
        description: 'A name in capitals; each call costs a dollar.',
        params: [{ name: 'name', type: { kind: 'string' }, required: true }],
        dataDependency: 'none',
        additions: {},
        effects: {},
        output: { kind: 'value', type: { kind: 'string' } },
      },
    },
  ],
  create: () => ({
    invokePlugin: async ({ config }: { config: Record<string, unknown> }) => {
      const name = typeof config.name === 'string' ? config.name : '';
      counterFs.appendFileSync(counterPath.join(__dirname, 'asked.jsonl'), `${JSON.stringify(name)}\n`);
      return { text: name.toUpperCase(), costMicrodollars: 1_000_000 };
    },
  }),
};
