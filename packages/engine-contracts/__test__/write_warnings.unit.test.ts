import { METHODS } from '../protocol';

describe('a write answer may carry warnings', () => {
  it('keeps warnings on a link answer', () => {
    expect(METHODS.linkRecords.result.parse({ created: true, warnings: ['w'] })).toEqual({ created: true, warnings: ['w'] });
    expect(METHODS.unlinkRecords.result.parse({ removed: true, warnings: ['w'] })).toEqual({ removed: true, warnings: ['w'] });
  });

  it('keeps warnings on a delete, create and update answer', () => {
    expect(METHODS.deleteRecord.result.parse({ warnings: ['w'] })).toEqual({ warnings: ['w'] });
    const ref = { adapterType: 'crm', externalId: 'c-1', recordType: 'Company', data: {} };
    expect(METHODS.createRecord.result.parse({ ...ref, warnings: ['w'] })).toMatchObject({ warnings: ['w'] });
    expect(METHODS.updateRecord.result.parse({ ...ref, warnings: ['w'] })).toMatchObject({ warnings: ['w'] });
  });

  it('lets warnings that are not a list of text through, so a write that landed is never refused', () => {
    const ref = { adapterType: 'crm', externalId: 'c-1', recordType: 'Company', data: {} };
    expect(METHODS.createRecord.result.parse({ ...ref, warnings: [1] })).toMatchObject({ warnings: [1] });
    expect(METHODS.updateRecord.result.parse({ ...ref, warnings: 5 })).toMatchObject({ warnings: 5 });
    expect(METHODS.deleteRecord.result.parse({ warnings: 'w' })).toEqual({ warnings: 'w' });
    expect(METHODS.linkRecords.result.parse({ created: true, warnings: 'w' })).toEqual({ created: true, warnings: 'w' });
    expect(METHODS.unlinkRecords.result.parse({ removed: true, warnings: null })).toEqual({ removed: true, warnings: null });
  });

  it('answers without warnings still parse', () => {
    expect(METHODS.linkRecords.result.parse({ created: true })).toEqual({ created: true });
  });
});
