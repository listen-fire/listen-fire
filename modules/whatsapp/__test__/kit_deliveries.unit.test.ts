// The test kit starts each of the module's write programs from a delivery the
// module declares (`lf.kit.deliveries`): a body file and Meta's signature
// header, committed. Each signature is recomputed here, so a body edited
// without its signature fails by name here and not as a 401 in the tool.

import { createHmac } from 'node:crypto';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

import { z } from 'zod';

import packageJson from '../package.json';

const root = join(__dirname, '..');

const deliveries = z
  .object({
    webhookSecret: z.string().min(1),
    programs: z.record(z.string(), z.object({ body: z.string(), headers: z.record(z.string(), z.string()) })),
  })
  .parse(packageJson.lf.kit.deliveries);

const programs = readdirSync(join(root, packageJson.lf.kit.writes))
  .filter((file) => file.endsWith('.mvt'))
  .map((file) => file.replace(/\.mvt$/, ''))
  .sort();

describe('the deliveries the module test kit starts its write programs from', () => {
  it('declares one for each write program', () => {
    expect(Object.keys(deliveries.programs).sort()).toEqual(programs);
  });

  for (const [program, delivery] of Object.entries(deliveries.programs)) {
    it(`${program}: the committed signature is Meta's, over the body file's bytes, with the declared secret`, () => {
      const bytes = readFileSync(join(root, delivery.body));
      const signature = `sha256=${createHmac('sha256', deliveries.webhookSecret).update(bytes).digest('hex')}`;
      expect(delivery.headers['x-hub-signature-256']).toBe(signature);
    });

    it(`${program}: the body is one inbound message, and its text (a document's caption) is its own`, () => {
      const body = z
        .object({ entry: z.array(z.object({ changes: z.array(z.object({ value: z.object({ messages: z.array(z.object({ text: z.object({ body: z.string() }).optional(), document: z.object({ caption: z.string() }).optional() })) }) })) })) })
        .parse(JSON.parse(readFileSync(join(root, delivery.body), 'utf8')));
      const messages = body.entry.flatMap((entry) => entry.changes).flatMap((change) => change.value.messages);
      expect(messages).toHaveLength(1);
      const listen = readFileSync(join(root, packageJson.lf.kit.writes, `${program}.mvt`), 'utf8');
      const own = messages[0]?.text?.body ?? messages[0]?.document?.caption;
      expect(listen).toContain(`m.Body == "${own}"`);
    });
  }
});
