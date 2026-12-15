// Jest's half of taking a prompt file in as text: the file becomes a module
// whose default export is its text, as esbuild's text loader makes it.
module.exports = {
  process(source) {
    return { code: `module.exports = { __esModule: true, default: ${JSON.stringify(source)} };` };
  },
};
