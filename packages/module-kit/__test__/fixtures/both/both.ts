// A component no kit build makes: it imports the call handle and exports both
// kinds of entry, to test that a host refuses it.

import '../../../component/install';

import * as scope from 'lf:module/call-scope@0.1.0';

const handle = async (): Promise<string> => JSON.stringify({ imported: typeof scope });

export const adapter = { handle };
export const scopedAdapter = { handle };
