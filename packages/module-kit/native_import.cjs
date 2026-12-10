// Node's own `import()` and WebAssembly, for loading a WebAssembly component
// (see `component_host.ts`). Compiled from TypeScript as CommonJS, `import()`
// becomes `require()`, and inside a test runner's module system (jest's) it has
// no loader at all; there, too, a core module compiled by the runner's own
// WebAssembly is refused by the one jco's JavaScript instantiates with. This
// file, loaded by Node's own `require`, keeps both.
module.exports = {
  importEsm: (specifier) => import(specifier),
  compileWasm: (bytes) => WebAssembly.compile(bytes),
};
