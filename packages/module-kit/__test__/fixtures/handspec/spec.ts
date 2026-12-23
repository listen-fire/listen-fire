// The plugins a manifest written by hand declares, in forms a module not built with the TypeScript kit
// may send: positional inputs in an order other than the key order of `argTypes`, an input with no
// type, an option set that is open, a list that is unordered, a tuple, and an effect no kit emits.
// Both the component and its test read it, so it holds no import of the component's world.

export const HAND_PLUGINS = {
  package: '@acme/handspec',
  plugins: [
    {
      name: 'mixed-up',
      spec: {
        args: ['second', 'first', 'ghost', 'extras'],
        requiredArgs: ['second', 'ghost'],
        fedArgs: [{ name: 'fed', required: true as const }],
        priced: true,
        argTypes: {
          first: { kind: 'enum', values: ['x', 'y'], open: true },
          second: { kind: 'list', element: { kind: 'string' }, unordered: true },
          extras: { kind: 'tuple', elements: [{ kind: 'string' }, { kind: 'number' }] },
          fed: { kind: 'string' },
        },
        effects: { reads: ['the web'], teleports: true },
        output: { kind: 'value', type: { kind: 'union', members: [{ kind: 'string' }, { kind: 'absent' }] } },
        description: 'Written by hand.',
        pure: true,
        maxAgeSeconds: 30,
      },
    },
  ],
};
