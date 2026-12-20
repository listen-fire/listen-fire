// An email arrives as a record that names itself (`recordId`). The host reads a landing that names no record through
// the module itself, so the files and edges off it would come back as plain data: an attachment's `File` then is not a
// file a program can read.

import { emailArrival } from '../adapter';

function present(payload: Record<string, unknown>, deliveryId: string) {
  const arrival = emailArrival(payload, deliveryId);
  if (!('landing' in arrival)) throw new Error('an email arrives, it is not removed');
  return arrival;
}

describe('the arrival of an email', () => {
  it('names the record by the message id, else the id the provider delivered it under', () => {
    expect(present({ messageId: '<m-1@example.com>', recipient: 'in+k@lf.test' }, 'em_1').landing).toMatchObject({ recordId: '<m-1@example.com>', recordType: 'Email' });
    expect(present({ recipient: 'in+k@lf.test' }, 'em_2').landing).toMatchObject({ recordId: 'em_2', recordType: 'Email' });
  });

  it('names the same record as its identity, so a redelivery is one record', () => {
    const arrival = present({ messageId: '<m-1@example.com>' }, 'em_1');
    expect(arrival.landing.recordId).toBe(arrival.identity);
  });
});
