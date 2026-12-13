// The surface a program reads, pinned: the Email record, its Attachments and
// the Emails edge. `@lf/resend` and `@lf/mailgun` hold the same fixture
// (scripts/check-email-shared.cjs), so a program that changes only the name
// it connects reads the same fields. The fixture was written from
// `@lf/email` 0.14.1's adapter, the module both replace.

import { META_RECORD_TYPE, makeUnstablePosition } from 'movement-engine/public/catalog';

import fixture from './description.fixture.json';
import { EmailAdapter, EMAIL_ATTACHMENT_TYPE_ID, EMAIL_RECORD_TYPE_ID } from '../index';

const adapter = new EmailAdapter({ fetchAttachment: async () => { throw new Error('no bytes here'); } });

describe('the email surface', () => {
  it('describes the Email record, its Attachments and the Emails edge as @lf/email did', async () => {
    const described = {
      entryPoints: await adapter.listEntryPoints(),
      email: await adapter.describe(EMAIL_RECORD_TYPE_ID),
      attachment: await adapter.describe(EMAIL_ATTACHMENT_TYPE_ID),
      root: (await adapter.edgesFrom(makeUnstablePosition({ adapterType: adapter.adapterType, recordType: META_RECORD_TYPE, data: {} })))?.descriptor,
    };
    expect(JSON.parse(JSON.stringify(described))).toEqual(fixture);
  });
});
