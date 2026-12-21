// The fake MCP server for the module test kit (`lf.kit.fake`): the module's own test server (fake_server.ts), kind
// `kit`, behind the token the kit's credential answers give. Prints `listening <url>` once it answers.
// The server is TypeScript and the package is CommonJS, so esbuild bundles it here, in memory, as the module's build does.

const { buildSync } = require('esbuild');
const Module = require('node:module');
const path = require('node:path');

const KIT_TOKEN = 'kit-mcp-token';

const entry = path.join(__dirname, 'fake_server.ts');
const { outputFiles } = buildSync({ entryPoints: [entry], bundle: true, platform: 'node', format: 'cjs', write: false, logLevel: 'error' });
const compiled = new Module(entry);
compiled.filename = entry;
compiled.paths = Module._nodeModulePaths(__dirname);
compiled._compile(outputFiles[0].text, entry);

compiled.exports
  .startFakeMcpServer({ kind: 'kit', token: KIT_TOKEN })
  .then((fake) => {
    console.log(`listening ${fake.url}`);
  })
  .catch((error) => {
    console.error(error);
    process.exit(1);
  });
