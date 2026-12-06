import { DOCUMENT_STORE_OWNER, wireFileRef, wireFileSource } from '../file_ref';

describe("a file in a module's wire spelling", () => {
  it('names an owning instance by its type and handle, never its credential or construction args', () => {
    expect(wireFileSource({ adapterType: 'gmail', credentialId: 'acme_mail', constructionArgs: { inbox: 'ops' }, handle: 'h1' })).toEqual({
      ownerAdapterType: 'gmail',
      handle: 'h1',
    });
  });

  it('names a document-store file by the store owner and its key', () => {
    expect(wireFileSource({ store: 'document', objectUri: 'movement-files/t/a.pdf' })).toEqual({ ownerAdapterType: DOCUMENT_STORE_OWNER, handle: 'movement-files/t/a.pdf' });
  });

  it('keeps the earlier spelling as it is', () => {
    expect(wireFileSource({ ownerAdapterType: 'crm', handle: 'h2' })).toEqual({ ownerAdapterType: 'crm', handle: 'h2' });
  });

  it("keeps a descriptor's metadata and url, its source respelled", () => {
    expect(wireFileRef({ __brand: 'FileRef', name: 'r.pdf', url: 'https://x/r', source: { adapterType: 'crm', credentialId: 'c', handle: 'h3' } })).toEqual({
      __brand: 'FileRef',
      name: 'r.pdf',
      url: 'https://x/r',
      source: { ownerAdapterType: 'crm', handle: 'h3' },
    });
  });
});
