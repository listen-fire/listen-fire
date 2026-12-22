// Builds models-echo.wasm (or another of `built` below, by its name) from models_echo.ts with module-kit's component
// build, as a module that fills a role is built. Prints its path.
//
//   node apps/cli/src/__test__/kit_models_echo/build.mjs [broken|asking|lax-methods|lax-protocol|lax-request|refuses-then-asks|ocr-lax|files-lax|judge-lax|empty-text|over-ceiling|answers-failures|forgets-secret|leaks-secret|refuses-settings|refuses-address|ocr-vendor|files-vendor|files-empty-open|files-last-byte|files-lost-put|files-stores-anyway|files-lost-answer|judge-asker|judge-picks-anyway|judge-never-asks|judge-picks-past]

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../../../packages/module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export async function buildModelsEcho(which = 'good') {
  const built = {
    good: ['component.ts', 'models-echo.wasm'],
    broken: ['broken_component.ts', 'broken-manifest.wasm'],
    asking: ['asking_component.ts', 'asks-hosts.wasm'],
    'lax-methods': ['lax_methods_component.ts', 'lax-methods.wasm'],
    'lax-protocol': ['lax_protocol_component.ts', 'lax-protocol.wasm'],
    'lax-request': ['lax_request_component.ts', 'lax-request.wasm'],
    'refuses-then-asks': ['refuses_then_asks_component.ts', 'refuses-then-asks.wasm'],
    'ocr-lax': ['ocr_lax_component.ts', 'ocr-lax.wasm', 'ocr'],
    'files-lax': ['files_lax_component.ts', 'files-lax.wasm', 'files'],
    'judge-lax': ['judge_lax_component.ts', 'judge-lax.wasm', 'judge'],
    'empty-text': ['empty_text_component.ts', 'empty-text.wasm'],
    'over-ceiling': ['over_ceiling_component.ts', 'over-ceiling.wasm'],
    'answers-failures': ['answers_failures_component.ts', 'answers-failures.wasm'],
    'forgets-secret': ['forgets_secret_component.ts', 'forgets-secret.wasm'],
    'leaks-secret': ['leaks_secret_component.ts', 'leaks-secret.wasm'],
    'refuses-settings': ['refuses_settings_component.ts', 'refuses-settings.wasm'],
    'refuses-address': ['refuses_address_component.ts', 'refuses-address.wasm'],
    'ocr-vendor': ['ocr_vendor_component.ts', 'ocr-vendor.wasm', 'ocr'],
    'files-vendor': ['files_vendor_component.ts', 'files-vendor.wasm', 'files'],
    'files-empty-open': ['files_empty_open_component.ts', 'files-empty-open.wasm', 'files'],
    'files-last-byte': ['files_last_byte_component.ts', 'files-last-byte.wasm', 'files'],
    'files-lost-put': ['files_lost_put_component.ts', 'files-lost-put.wasm', 'files'],
    'files-stores-anyway': ['files_stores_anyway_component.ts', 'files-stores-anyway.wasm', 'files'],
    'files-lost-answer': ['files_lost_answer_component.ts', 'files-lost-answer.wasm', 'files'],
    'judge-asker': ['judge_asker_component.ts', 'judge-asker.wasm', 'judge', ['models']],
    'judge-picks-anyway': ['judge_picks_anyway_component.ts', 'judge-picks-anyway.wasm', 'judge', ['models']],
    'judge-never-asks': ['judge_never_asks_component.ts', 'judge-never-asks.wasm', 'judge', ['models']],
    'judge-picks-past': ['judge_picks_past_component.ts', 'judge-picks-past.wasm', 'judge', ['models']],
  };
  const [entry, out, role = 'models', capabilities] = built[which] ?? built.good;
  await buildComponent({ entry: path.join(here, entry), out: path.join(here, out), role, capabilities });
  return path.join(here, out);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildModelsEcho(process.argv[2]));
}
