// The real role modules other than models-anthropic, loaded in this process by `loadRoleBytes` and
// answering one call each against the fake vendor of their own tests. Each needs its built file
// (`build:component` of the module); a missing file fails the test by its path.

import { readFileSync } from 'node:fs';
import path from 'node:path';

import { scannedPdfOf, textImage } from 'module-runtime/module-wire';

import { loadRoleBytes } from '../component_role_host';
import { fakeGemini } from '../../../role-modules/models-gemini/__test__/fake_vendor';
import { fakeOpenAi } from '../../../role-modules/models-openai/__test__/fake_vendor';
import { fakeGeminiApi, replyOf } from '../../../role-modules/ocr-gemini/__test__/fake_gemini_api';
import { TEST_ACCESS_KEY_ID, TEST_BUCKET, TEST_REGION, TEST_SECRET_ACCESS_KEY, fakeS3 } from '../../../role-modules/files-s3/__test__/fake_s3';

const REPO = path.resolve(__dirname, '../../..');
const built = (module: string) => new Uint8Array(readFileSync(path.join(REPO, 'role-modules', module, 'dist', `${module}.wasm`)));

const asked = { label: 'extract', system: 'Answer briefly.', userMessage: 'Say hello.', model: 'claude-sonnet-5', maxTokens: 100, maxContinuations: 5 };

describe('each real role module loads in Node and answers one call against its fake vendor', () => {
  it('models-gemini answers models.call', async () => {
    const vendor = await fakeGemini();
    try {
      const role = await loadRoleBytes(built('models-gemini'), {
        role: 'models',
        name: 'models-gemini',
        shown: 'models-gemini.wasm',
        reaches: ['generativelanguage.googleapis.com'],
        baseUrlOverride: vendor.url,
        settings: { api_key: 'kit-test-key-not-real' },
      });
      expect(role.manifest).toMatchObject({ slot: 'models', name: '@lf/gemini' });
      expect(await role.call('models.call', asked)).toMatchObject({ text: 'Hello from the fake vendor' });
      expect(vendor.received).toHaveLength(1);
    } finally {
      await vendor.close();
    }
  });

  it('models-openai answers models.call', async () => {
    const vendor = await fakeOpenAi();
    try {
      const role = await loadRoleBytes(built('models-openai'), {
        role: 'models',
        name: 'models-openai',
        shown: 'models-openai.wasm',
        reaches: ['api.openai.com'],
        baseUrlOverride: vendor.url,
        settings: { api_key: 'kit-test-key-not-real' },
      });
      expect(role.manifest).toMatchObject({ slot: 'models', name: '@lf/openai' });
      expect(await role.call('models.call', asked)).toMatchObject({ text: 'Hello from the fake vendor' });
      expect(vendor.received).toHaveLength(1);
    } finally {
      await vendor.close();
    }
  });

  it('ocr-gemini answers ocr.read', async () => {
    const vendor = await fakeGeminiApi([replyOf({ text: 'ACME ROBOTICS' })]);
    try {
      const role = await loadRoleBytes(built('ocr-gemini'), {
        role: 'ocr',
        name: 'ocr-gemini',
        shown: 'ocr-gemini.wasm',
        reaches: ['generativelanguage.googleapis.com'],
        baseUrlOverride: vendor.url,
        settings: { api_key: 'kit-test-key-not-real' },
      });
      expect(role.manifest).toMatchObject({ slot: 'ocr', name: '@lf/gemini' });
      const pdf = scannedPdfOf([textImage(['ACME ROBOTICS'])]);
      expect(await role.call('ocr.read', { bytes: pdf.toString('base64'), contentType: 'application/pdf', name: 'deck.pdf', label: 'file_text' })).toMatchObject({ text: 'ACME ROBOTICS' });
      expect(vendor.seen).toHaveLength(1);
    } finally {
      await vendor.close();
    }
  });

  it('files-s3 answers files.put and files.open', async () => {
    const store = await fakeS3();
    try {
      const role = await loadRoleBytes(built('files-s3'), {
        role: 'files',
        name: 'files-s3',
        shown: 'files-s3.wasm',
        reachesAnyHost: true,
        baseUrlOverride: store.url,
        settings: { bucket: TEST_BUCKET, region: TEST_REGION, access_key_id: TEST_ACCESS_KEY_ID, secret_access_key: TEST_SECRET_ACCESS_KEY },
      });
      expect(role.manifest).toMatchObject({ slot: 'files', name: '@lf/s3' });
      expect(await role.call('files.put', { key: 'acme/1', contentType: 'text/plain', bytes: 'aGk=' })).toEqual({ key: 'acme/1' });
      expect(await role.call('files.open', { key: 'acme/1' })).toMatchObject({ bytes: 'aGk=' });
      expect(store.seen.every((one) => one.signed)).toBe(true);
    } finally {
      await store.close();
    }
  });
});
