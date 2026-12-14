// The person matcher over a real client: whatever it finds, a rule found.

import type { AffinityAPIClient } from '../api_client';

import { AffinityOperations } from '../operations';

export function findMatchingPersonWith(client: AffinityAPIClient, query: { name: string; email: string }) {
  return new AffinityOperations(client).findMatchingPerson(query);
}
