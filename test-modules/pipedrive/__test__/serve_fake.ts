// Serves the fake Pipedrive for a project to run against by hand:
//   node --require tsx/cjs modules/pipedrive/__test__/serve_fake.ts [token] [port]
// Prints `listening <url>` once it answers. It holds a small account: two
// organizations, three persons and five deals: every link, and each link missing.
// Its page limit is 2, so the five deals take three pages, as the module test
// kit needs to see a second page without a fake holding hundreds of records.

import { startFakePipedrive } from './fake_pipedrive';
import { pipedriveDeal, pipedriveOrganization, pipedrivePerson } from './fixtures';

async function main(): Promise<void> {
  const fake = await startFakePipedrive({ apiToken: process.argv[2] ?? 'test-token', port: Number(process.argv[3] ?? 0), pageLimit: 2 });
  fake.organization(pipedriveOrganization());
  fake.organization(pipedriveOrganization({ id: 8, name: 'Globex', website: 'https://globex.example', address: null }));
  fake.person(pipedrivePerson());
  fake.person(pipedrivePerson({ id: 6, name: 'Grace Hopper', first_name: 'Grace', last_name: 'Hopper', org_id: 8, emails: [{ value: 'grace@globex.example', primary: true, label: 'work' }], phones: [] }));
  fake.person(pipedrivePerson({ id: 9, name: 'Freelance Fred', first_name: 'Fred', last_name: 'Freelance', org_id: null, emails: [], phones: [] }));
  fake.deal(pipedriveDeal());
  fake.deal(pipedriveDeal({ id: 12, title: 'Globex pilot', person_id: 6, org_id: 8, value: 12000, status: 'won' }));
  fake.deal(pipedriveDeal({ id: 13, title: 'Fred consulting', person_id: 9, org_id: null, value: 800 }));
  fake.deal(pipedriveDeal({ id: 14, title: 'Globex expansion', person_id: null, org_id: 8, value: 30000 }));
  fake.deal(pipedriveDeal({ id: 15, title: 'Unassigned lead', person_id: null, org_id: null, value: 0 }));
  console.log(`listening ${fake.url}`);
}

void main();
