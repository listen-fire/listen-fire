import { parse } from 'tldts';

import { AffinityAPIClient } from './api_client';
import { logger } from 'movement-engine/public/log';

/** The URL a domain or address names, `https://` assumed; null when it is none. */
function urlOf(raw: string): URL | null {
  const trimmed = raw.trim();
  for (const candidate of [trimmed, `https://${trimmed}`]) {
    try {
      return new URL(candidate);
    } catch {
      // try the next spelling
    }
  }
  return null;
}

/** Email addresses are compared case-insensitively across every Affinity write
 *  path. Affinity enforces one person per address and adjudicates it with a
 *  rule broader than `===` — a live create was rejected ("There exists a
 *  contact with this email address.") for an address the search had just
 *  returned and an exact compare walked past.
 *
 *  Normalization is for MATCHING only; addresses are written as authored.
 *  Returns null for an address that is absent or all whitespace, so callers
 *  can guard rather than compare null to null and "match" the first person
 *  with no email at all. */
function normalizeEmail(email: string | null | undefined): string | null {
  const normalized = email?.trim().toLowerCase();
  return normalized ? normalized : null;
}

/** True when `candidates` already contains `email`, ignoring case and padding.
 *  The predicate behind "does this person already own this address?" — an
 *  exact compare here appends a second, differently-cased copy of an address
 *  the record already has. */
function ownsEmail(candidates: (string | null | undefined)[] | null | undefined, email: string | null | undefined): boolean {
  const wanted = normalizeEmail(email);
  if (!wanted) return false;
  return (candidates ?? []).some((candidate) => normalizeEmail(candidate) === wanted);
}

/** The bare host of a domain as Affinity holds it — `veltha.ai` from
 *  `veltha.ai`, from `https://www.veltha.ai/careers`, from `  Veltha.ai  `.
 *
 *  Affinity stores an organization's domain as a bare host and its `term`
 *  search is a SUBSTRING match against that stored string. `https://veltha.ai`
 *  is not a substring of `veltha.ai`, so a search by URL origin matched
 *  nothing at all — the lookup fell through to the name search and, whenever
 *  the name had drifted, created a second company for one that was already
 *  there. A leading `www.` goes for the same reason: it is not in what
 *  Affinity stored.
 *
 *  Normalization is for MATCHING only, exactly like `normalizeEmail` — the
 *  domain is written as authored. */
function domainHost(domain: string): string | null {
  const host = urlOf(domain)?.hostname;
  return host ? host.replace(/^www\./, '') : null;
}

/** Split a full name at its last token: the last whitespace-separated token
 *  is the surname, everything before it the given name. Wrong for some names
 *  ("Hong Yan Hank Wu" is right; "Ana de Armas" is not). A program writes
 *  `First name` and `Last name`; only a Person valued custom field written as
 *  a name reaches this.
 *
 *  A single token has no surname to find. Affinity's own person records carry
 *  a nullable last name, so the surname is left BLANK rather than duplicating
 *  the token: a blank field reads as incomplete and is fixable, while "Cher
 *  Cher" is invented data nobody can tell from authored data. */
function splitNameByLastToken(name: string): { firstName: string; lastName: string } {
  const tokens = name.trim().split(/\s+/).filter(Boolean);
  if (tokens.length < 2) return { firstName: tokens[0] ?? '', lastName: '' };
  return { firstName: tokens.slice(0, -1).join(' '), lastName: tokens[tokens.length - 1] };
}

export type AffinityOrganisation = Awaited<ReturnType<AffinityAPIClient['findManyOrganisations']>>[number];

/** What an organisation search answers: the one organisation a rule decided,
 *  or, when no rule decides, every organisation the name search found. The
 *  module never chooses among those; the engine's judge does. */
export type OrganisationMatch =
  | { kind: 'decided'; rule: 'domain' | 'exact workspace name'; organisation: AffinityOrganisation }
  | { kind: 'candidates'; organisations: AffinityOrganisation[] };

async function matchOrganisation(
  client: AffinityAPIClient,
  { name, domain }: { name: string; domain?: string | null },
): Promise<OrganisationMatch> {
  const answer = (match: OrganisationMatch): OrganisationMatch => {
    logger.info('[affinity.matchOrganisation] answered', {
      name,
      domain: domain ?? null,
      ...(match.kind === 'decided'
        ? { rule: match.rule, orgId: match.organisation.id }
        : { candidates: match.organisations.length }),
    });
    return match;
  };
  const named = (org: AffinityOrganisation) => !org.global && org.name?.toLowerCase() === name.toLowerCase();

  const normalisedDomain = domain ? domainHost(domain) : null;
  if (normalisedDomain) {
    const parsedDomain = parse(normalisedDomain);
    const holdsDomain = (org: AffinityOrganisation) =>
      org.domain
        ? domainHost(org.domain) === normalisedDomain ||
          parsedDomain.domain === parse(org.domain)?.domain ||
          !!org.domains?.map((domain) => domainHost(domain)).includes(normalisedDomain)
        : false;
    const orgsByDomain = await client.findManyOrganisations({
      search: normalisedDomain,
      includeGlobal: true,
      enough: holdsDomain,
    });
    const orgByDomain = orgsByDomain.find(holdsDomain);
    if (orgByDomain) return answer({ kind: 'decided', rule: 'domain', organisation: orgByDomain });

    const orgByDomainByName = name ? orgsByDomain.find(named) : undefined;
    if (orgByDomainByName) return answer({ kind: 'decided', rule: 'exact workspace name', organisation: orgByDomainByName });
  }

  // An empty name would search the whole workspace.
  if (!name.trim()) return answer({ kind: 'candidates', organisations: [] });

  // One search answers both sets: Affinity's name search spans the workspace
  // AND its global dataset, each record flagged `global`. An exact name
  // decides only inside the workspace: a global record shares its name with
  // every company of that name.
  const orgsByName = await client.findManyOrganisations({
    search: name,
    includeGlobal: true,
    enough: named,
  });
  const orgByName = orgsByName.find(named);
  if (orgByName) return answer({ kind: 'decided', rule: 'exact workspace name', organisation: orgByName });
  return answer({ kind: 'candidates', organisations: orgsByName });
}

/** The organisation a rule decided, or null: what a create looks for before it
 *  creates, and what a name written into an Organization valued field finds. */
async function findMatchingOrganisation(
  client: AffinityAPIClient,
  query: { name: string; domain?: string | null },
): Promise<AffinityOrganisation | null> {
  const match = await matchOrganisation(client, query);
  return match.kind === 'decided' ? match.organisation : null;
}

export { findMatchingOrganisation, matchOrganisation, normalizeEmail, ownsEmail, splitNameByLastToken };
