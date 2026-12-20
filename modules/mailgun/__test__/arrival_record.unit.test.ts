// An email arrives as a record that names itself (`recordId`). The host reads a landing that names no record through
// the module itself, so the files and edges off it would come back as plain data: an attachment's `File` then is not a
// file a program can read.

import { EmailAdapter, emailArrival } from '../index';
import { makeUnstablePosition } from 'movement-engine/public/catalog';

function present(payload: Record<string, unknown>, deliveryId: string) {
  const arrival = emailArrival(payload, { identityOf: deliveryId });
  if (!('landing' in arrival)) throw new Error('an email arrives, it is not removed');
  return arrival;
}

describe('the arrival of an email', () => {
  it('names the record by the identity its module gives, never by the message id the sender writes', () => {
    expect(present({ messageId: '<m-1@example.com>', recipient: 'in+k@lf.test' }, 'em_1').landing).toMatchObject({ recordId: 'em_1', recordType: 'Email' });
  });

  it('names the same record as its identity, so a redelivery is one record', () => {
    const arrival = present({ messageId: '<m-1@example.com>' }, 'em_1');
    expect(arrival.landing.recordId).toBe(arrival.identity);
    expect(arrival.identity).toBe('em_1');
  });
});

describe('the File of an attachment whose name or type the sender wrote', () => {
  const fileOf = async (attachment: Record<string, unknown>) => {
    const adapter = new EmailAdapter({ fetchAttachment: async () => { throw new Error('no bytes here'); } });
    const position = makeUnstablePosition({ adapterType: adapter.adapterType, recordType: 'Attachment', data: attachment });
    const file: unknown = await adapter.getFieldValue({ position, fieldId: 'File' });
    if (typeof file !== 'object' || file === null || !('name' in file)) throw new Error('an attachment with a link has a File');
    return file;
  };

  it('is cut to what the host takes of a name and a type, so one hostile name cannot fail its own read', async () => {
    const file = await fileOf({ key: 'h', filename: `${'é'.repeat(600)}`, contentType: `text/${'x'.repeat(300)}` });
    expect(file).toMatchObject({ name: 'é'.repeat(512), contentType: `text/${'x'.repeat(250)}` });
  });

  it('has no control character in its name, and a name of only those is called attachment', async () => {
    expect(await fileOf({ key: 'h', filename: 'a\u0000b\nc.txt' })).toMatchObject({ name: 'abc.txt' });
    expect(await fileOf({ key: 'h', filename: '\u0001\u0002' })).toMatchObject({ name: 'attachment' });
  });
});

