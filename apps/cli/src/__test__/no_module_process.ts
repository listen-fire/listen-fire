// Imported first by a test whose module runs in process as a WebAssembly
// component: serve-module, should anything start it, fails by name.

import { join } from 'node:path';

process.env.LF_SERVE_MODULE = join(__dirname, 'serve_module_refused.sh');
