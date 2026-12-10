// Pipedrive's manifest: what the host's catalog, editor, handbook and checker
// read about the adapter, construction-free. Data only.

import type { AdapterManifest } from 'movement-engine/public/adapter';

import { PIPEDRIVE_ADAPTER_TYPE } from './types';

const PIPEDRIVE_HANDBOOK_CONTENT = `Pipedrive as a graph: your deals, persons and organizations, with the links between them. The credential holds a personal API token; a program never holds it.

### reading and following links

\`\`\`
deal = first(pd-[d:Deals WHERE d.Status == "open"]->)
who = deal-[:Person]->
company = deal-[:Organization]->
employer = who-[:Organization]->
\`\`\`

A deal leads to its \`Person\` and its \`Organization\`, a person to its \`Organization\`. Each is empty when the record is linked to none, and following one costs a request. Pipedrive is asked for no filter: a WHERE runs over what comes back, so give a walk over a large account a LIMIT.

### creating a person

\`\`\`
write pd-[:Persons]-> { Name: "Ada Lovelace", Email: "ada@example.com", Phone: "+441234567" }
\`\`\`

\`Name\` is required. \`Email\` and \`Phone\` become the person's one primary email and phone. Nothing else is written, updated or deleted.`;

/** Static manifest. A read graph with one write (a person), no listens. */
export const PIPEDRIVE_MANIFEST: AdapterManifest = {
  adapterType: PIPEDRIVE_ADAPTER_TYPE,
  displayName: 'Pipedrive',
  website: 'https://www.pipedrive.com',
  category: 'CRM',
  description: 'Pipedrive deals, persons and organizations. Read them, follow a deal to its person and organization, and add a person.',
  authoringHints:
    'Follow links by edge, never by id: deal-[:Person]->, deal-[:Organization]->, person-[:Organization]->. ' +
    'Pipedrive is asked for no filter, so a WHERE runs over what comes back: LIMIT a walk of a large account. ' +
    'Create a person with write pd-[:Persons]-> { Name, Email, Phone }. Nothing else is writable.',
  handbookSection: {
    title: 'Pipedrive: deals, persons and organizations',
    content: PIPEDRIVE_HANDBOOK_CONTENT,
  },
  supportedTriggers: [],
  methods: ['listEntryPoints', 'describe', 'edgesFrom', 'getFieldValue', 'getRelated', 'createRecord'],
  requiredCredentialType: 'PIPEDRIVE',
  triggerKinds: ['PIPEDRIVE'],
};
