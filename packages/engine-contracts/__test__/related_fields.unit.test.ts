// A record may come with the values of the fields the request named. Every
// layer that checks a related answer or request by these schemas (the served
// module's client, an installed component's host, the module-side server, the
// in-process check) strips an unknown member, so the schemas must name it.
import { METHODS } from '../index';

const position = { adapterType: 'chat', recordType: 'Channel', identity: { kind: 'stable', recordId: 'C1' } };

describe('fields with a related record', () => {
  it('a getRelated item keeps the values it came with, null included', () => {
    const answer = [{ position, fields: { Name: 'alerts', Topic: null, Members: ['U1'] } }];
    expect(METHODS.getRelated.result.parse(answer)).toEqual(answer);
  });

  it('an iterateRelatedPage item keeps them too', () => {
    const page = { items: [{ position, fields: { Name: 'alerts' } }], nextCursor: 'c2' };
    expect(METHODS.iterateRelatedPage.result.parse(page)).toEqual(page);
  });

  it('an item with no fields stays without them', () => {
    expect(METHODS.getRelated.result.parse([{ position }])).toEqual([{ position }]);
  });

  it('fields are values by name, not a list', () => {
    expect(METHODS.getRelated.result.safeParse([{ position, fields: ['Name'] }]).success).toBe(false);
  });

  it('a request keeps the names it asks for, on either method', () => {
    const request = { position: { adapterType: 'chat', recordType: null, identity: { kind: 'unstable' } }, fieldId: 'Channels', direction: 'outgoing', fields: ['Name'] };
    expect(METHODS.getRelated.params.parse(request)).toMatchObject({ fields: ['Name'] });
    expect(METHODS.iterateRelatedPage.params.parse(request)).toMatchObject({ fields: ['Name'] });
  });
});
