// What the module declares about files, and what its masker takes out of a
// failure: the token and a private link or upload address in every text of an
// error, whatever depth of causes it sits in and however the cause is written.

import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { RetriesExhaustedError } from 'module-kit/retry_fetch';
import { WriteMayHaveAppliedError } from 'module-kit/write_outcome';

import { slackModule } from '../index';
import packageJson from '../package.json';
import { maskedError, maskerFor } from '../secret_text';
import { loadedSlack, refusingStreams } from './loaded';
import { expectNoSecrets, LINK_SECRET, textsOf, TOKEN, UPLOAD_SECRET } from './stand_in';

describe('the module', () => {
  it('declares resolveFileRef and the files capability, and a component that reaches the hosts it names', () => {
    const loaded = loadedSlack(slackModule, {
      tenant: 'team-1',
      credential: { name: 'slack', fields: async () => ({ accessToken: TOKEN }), update: async () => {} },
      log: { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} },
      files: refusingStreams('no files'),
      kv: { get: async () => undefined, set: async () => {}, delete: async () => {}, list: async () => [], compareAndSet: async () => false },
    });
    expect(typeof loaded.adapter.resolveFileRef).toBe('function');
    expect(loaded.manifest.methods).toContain('resolveFileRef');
    expect(packageJson.lf.capabilities).toEqual(['files']);
    expect(packageJson.lf.component).toBe('dist/slack.wasm');
    expect(packageJson.lf.reaches).toEqual(['slack.com', 'files.slack.com']);
  });

  it('declares both upload POST patterns as requests that may be repeated', () => {
    const patterns = packageJson.lf.kit.onlyReads.map((entry) => `${entry.method} ${entry.path}`);
    expect(patterns).toEqual(expect.arrayContaining(['POST upload/v1/{address}', 'POST upload/{file}']));
  });

  const sources = readdirSync(join(__dirname, '..')).filter((name) => name.endsWith('.ts') && !name.endsWith('.d.ts'));

  it.each(sources)('%s imports no Node stream, Blob or form and holds no Buffer', (name) => {
    const text = readFileSync(join(__dirname, '..', name), 'utf8');
    expect(text).not.toMatch(/node:stream|new FormData|new Blob|\bBuffer\b|Readable\b/);
  });
});

describe('the masker', () => {
  const link = new URL(`https://files.slack.com/files-pri/T1-F1/deck.pdf?t=${LINK_SECRET}`);
  const upload = new URL(`https://files.slack.com/upload/v1/${UPLOAD_SECRET}`);
  const mask = maskerFor({ token: TOKEN, links: [link, upload] });

  it('takes the token and both addresses out of a message, written as they are, percent encoded or with escaped slashes', () => {
    const text = [`${TOKEN} ${link.href} ${upload.href}`, encodeURIComponent(link.href), link.href.split('/').join('\\/'), `POST ${upload.pathname}`].join('\n');
    expectNoSecrets([mask(text)]);
    expect(mask(text)).toContain('files.slack.com');
  });

  it('takes them out of every cause, a cause that is not an error, and the details of a spent retry', () => {
    const spent = new RetriesExhaustedError(`HTTP 502 after 4 attempts: ${link.href}`, { status: 502, attempts: 4, waitedMs: 10, cause: `closed ${upload.href}` });
    const failure = new WriteMayHaveAppliedError(`POST ${upload.pathname}: ${TOKEN}`, { cause: new Error(`outer ${link.href}`, { cause: spent }), status: 502 });
    const clean = maskedError(failure, mask);
    expectNoSecrets(textsOf(clean));
    expectNoSecrets([JSON.stringify(Reflect.get(clean instanceof Error ? clean : {}, 'cause') ?? '')]);
    expect(clean).toBeInstanceOf(WriteMayHaveAppliedError);
  });

  it('cuts a loop of causes rather than following it', () => {
    const first = new Error(`first ${TOKEN}`);
    const second = new Error('second', { cause: first });
    Object.assign(first, { cause: second });
    expectNoSecrets(textsOf(maskedError(first, mask)));
  });
});
