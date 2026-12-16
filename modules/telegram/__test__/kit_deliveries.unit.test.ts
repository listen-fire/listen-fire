// The test kit starts a write program that answers a received message from a
// delivery the module declares (`lf.kit.deliveries`): a body file and the
// secret token header Telegram echoes, committed. The header must equal the
// secret the kit connects the module with, and the body's text must be the
// one its program's listen names, so one delivery starts one program.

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

const programs = (): string[] =>
  readdirSync(join(root, packageJson.lf.kit.writes))
    .filter((file) => file.endsWith('.mvt'))
    .map((file) => file.replace(/\.mvt$/, ''))
    .sort();

describe('the deliveries the module test kit starts its write programs from', () => {
  it('declares one for each program whose write answers a received message, and for no other', () => {
    const answering = programs().filter((name) => readFileSync(join(root, packageJson.lf.kit.writes, `${name}.mvt`), 'utf8').includes('-[:Replies]->'));
    expect(answering.length).toBeGreaterThan(0);
    expect(Object.keys(deliveries.programs).sort()).toEqual(answering);
  });

  for (const [program, delivery] of Object.entries(deliveries.programs)) {
    it(`${program}: the header is the secret token Telegram echoes, the one the module's door checks`, () => {
      expect(delivery.headers['x-telegram-bot-api-secret-token']).toBe(deliveries.webhookSecret);
      expect(deliveries.webhookSecret).toMatch(/^[A-Za-z0-9_-]{1,256}$/);
    });

    it(`${program}: the body is one update with one message, and its text (or the caption of its file) is its own`, () => {
      const update = z.object({ update_id: z.number(), message: z.object({ message_id: z.number(), chat: z.object({ id: z.number() }), text: z.string().optional(), caption: z.string().optional() }) }).parse(JSON.parse(readFileSync(join(root, delivery.body), 'utf8')));
      const listen = readFileSync(join(root, packageJson.lf.kit.writes, `${program}.mvt`), 'utf8');
      expect(listen).toContain(`m.Text == "${update.message.text ?? update.message.caption}"`);
    });
  }

  it('declares the Bot API methods that read although they are POSTs, by name and not by the token in the path', () => {
    expect(packageJson.lf.kit.onlyReads).toEqual([{ method: 'POST', path: '/getFile' }]);
    expect(JSON.stringify(packageJson)).not.toMatch(/bot\d/);
  });
});
