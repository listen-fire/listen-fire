// The fake GitHub for the module test kit (`lf.kit.fake`), and for a project
// run against by hand:
//   node --require tsx/cjs modules/github/__test__/serve_fake.ts [token]
// Prints `listening <url>` once it answers and its account is seeded.
//
// The kit reads the fields and links of only the first three records of each
// list, so `acme/api`, first by full name, carries everything a link needs:
// a pull request and an issue, each labelled and commented on. The kit also
// needs one list long enough for a second page: GitHub pages repositories by
// 100, so the account holds 101. The notifications name a pull request, an
// issue and a release, newest first, so the first three reach both subjects.

import { startFakeGithub } from './fake_github';

const REPOSITORIES = 101;

async function main(): Promise<void> {
  const token = process.argv[2] ?? 'kit-token';
  const fake = await startFakeGithub({ token });
  fake.repo({ owner: 'acme', name: 'api', description: 'The API' });
  for (let n = 1; n < REPOSITORIES; n++) fake.repo({ owner: 'acme', name: `repo-${String(n).padStart(3, '0')}` });
  fake.pull('acme/api', { number: 42, title: 'Add retries', author: 'ada', labels: ['enhancement'], reviewers: ['henry'] });
  fake.issue('acme/api', { number: 7, title: 'Crash on boot', author: 'grace', labels: ['bug'], assignees: ['henry'] });
  fake.notify({ id: 't-review', reason: 'review_requested', repo: 'acme/api', type: 'PullRequest', number: 42, title: 'Add retries', updated_at: '2026-10-28T09:03:00Z', participating: true });
  fake.notify({ id: 't-mention', reason: 'mention', repo: 'acme/api', type: 'Issue', number: 7, title: 'Crash on boot', updated_at: '2026-10-28T09:02:00Z' });
  fake.notify({ id: 't-release', reason: 'subscribed', repo: 'acme/api', type: 'Release', title: 'v1.2.0', updated_at: '2026-10-28T09:01:00Z' });

  // Each at a fixed time, so every fresh fake answers as the last did.
  fake.comment('acme/api', 42, { body: 'Looks good to me.', author: 'henry', created_at: '2026-10-27T10:00:00Z' });
  fake.comment('acme/api', 7, { body: 'Seen on two machines.', author: 'ada', created_at: '2026-10-20T10:00:00Z' });
  console.log(`listening ${fake.url}`);
}

main().catch((error: unknown) => {
  console.error(error);
  process.exit(1);
});
