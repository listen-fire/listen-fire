const base = require('../../jest.config.base.cjs');

// `html-to-text` reads `domutils`, whose patched release ships as ES modules only.
module.exports = base.transpilingPackages(__dirname, [
  'domutils',
  'domhandler',
  'dom-serializer',
  'domelementtype',
  'entities',
]);
