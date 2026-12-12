// Builds one load time draw fixture with module-kit's component build.
//
//   node packages/module-kit/__test__/fixtures/loaddraw/build.mjs <direct|promise|timer|start_deep|handle_early>[_caught] <out.wasm>
//
// Prints the error the build fails with, as JSON, or the size it wrote.

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const [variant, out] = process.argv.slice(2);

try {
  const bytes = await buildComponent({ entry: path.join(here, `${variant}.ts`), out });
  console.log(JSON.stringify({ built: bytes }));
} catch (error) {
  // esbuild lists its failures in `errors`; componentize-qjs throws one message.
  const errors = Array.isArray(error?.errors) && error.errors.length > 0 ? error.errors.map((each) => each.text) : [String(error?.message ?? error)];
  console.log(JSON.stringify({ failed: errors }));
}
