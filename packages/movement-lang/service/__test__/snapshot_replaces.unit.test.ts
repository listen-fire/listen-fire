import { EMPTY_CATALOG_SNAPSHOT, fromCatalogSnapshot } from '../snapshot';

// The adapter names a module takes the place of reach the editor's catalog on
// the adapter's entry, as every other member of the spec does.
describe("an adapter's replaces", () => {
  it('reads back through the catalog, and stays absent where the entry has none', () => {
    const catalog = fromCatalogSnapshot({
      ...EMPTY_CATALOG_SNAPSHOT,
      adapters: {
        google_drive: { constructionArgs: [], package: '@lf/google-drive', replaces: ['google_sheets'], schemas: {} },
        attio: { constructionArgs: [], schemas: {} },
      },
    });
    expect(catalog.adapter('google_drive')?.replaces).toEqual(['google_sheets']);
    expect(catalog.adapter('attio')?.replaces).toBeUndefined();
  });
});
