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
/** A name as the rules compare it: padding gone and each run of white space
 *  one space. Case and punctuation are the rule's own. Absent is empty. */
function plainName(name: string | null | undefined): string {
  return (name ?? '').trim().replace(/\s+/g, ' ');
}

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
  // `acme.com.` is `acme.com` written as a fully qualified name.
  return host ? host.replace(/^www\./, '').replace(/\.$/, '') : null;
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

/** More than one record fits the rule that would decide which record a write
 *  lands on. The search's order is not documented, so taking the first would
 *  let two runs of one program update two different records; the write is
 *  refused before anything is written, naming what to add so one is found. */
class AffinityAmbiguousMatch extends Error {
  constructor(
    message: string,
    /** How many records fit the rule. */
    readonly count: number,
    /** The records, as the text names them. */
    readonly records: string = '',
  ) {
    super(`AffinityAdapter: ${message}`);
    this.name = 'AffinityAmbiguousMatch';
  }
}

/** A `unique by` names a field Affinity has no search for. The write fails
 *  before any request: finding nothing would let it create a second record of
 *  what the author meant to match. */
class AffinityUnsearchableKey extends Error {
  constructor(readonly field: string) {
    super(
      `AffinityAdapter: Affinity finds an organization by Domain and Name, and a person by Email, First name and Last name; 'unique by' names "${field}", which Affinity cannot search. Drop it from 'unique by'.`,
    );
    this.name = 'AffinityUnsearchableKey';
  }
}

const NAMED_RECORDS = 5;

/** The tied records one by one, up to five, then how many more. */
function namedRecords<T>(tied: T[], describe: (record: T) => string): string {
  const more = tied.length - NAMED_RECORDS;
  return tied.slice(0, NAMED_RECORDS).map(describe).join('; ') + (more > 0 ? ` and ${more} more` : '');
}

/** The one record in `fitting`, null for none. Every exact rule decides
 *  through it: records of the user's own are preferred over ones only on
 *  Affinity's global list, then ones that hold the key as their primary value
 *  (`isPrimary`) over ones that hold it otherwise, and more than one left
 *  refuses, the text naming them with `describe`. */
function theOneFitting<T>({
  fitting,
  isGlobal = () => false,
  isPrimary = () => false,
  describe,
  refusal,
}: {
  fitting: T[];
  isGlobal?: (record: T) => boolean;
  isPrimary?: (record: T) => boolean;
  describe: (record: T) => string;
  refusal: (count: number) => string;
}): T | null {
  const own = fitting.filter((record) => !isGlobal(record));
  const ownOrAll = own.length > 0 ? own : fitting;
  const primary = ownOrAll.filter(isPrimary);
  const standing = primary.length > 0 ? primary : ownOrAll;
  if (standing.length > 1) {
    const records = namedRecords(standing, describe);
    throw new AffinityAmbiguousMatch(`${refusal(standing.length)} They are: ${records}.`, standing.length, records);
  }
  return standing[0] ?? null;
}

/** Which rule found an organisation, logged with every match so a run's log
 *  shows why a company was found or why the write created one. */
type OrganisationRule = 'domain' | 'exact workspace name';

/** The registrable domain of a host. The public suffix list's private section
 *  is on, so a host on a shared service (`x.github.io`) is its own registrable
 *  domain and never climbs to the service's. */
function registrableDomain(host: string): string | null {
  return parse(host, { allowPrivateDomains: true }).domain;
}

/** The comparisons an organisation write's identity rules share, so the
 *  exact search and the judge's candidates read a record the same way. */
function organisationRules({ name, domain }: { name: string; domain?: string | null }) {
  const writtenName = plainName(name);
  const named = (org: AffinityOrganisation) => !org.global && plainName(org.name).toLowerCase() === writtenName.toLowerCase();

  const writtenHost = domain ? domainHost(domain) : null;
  const parent = writtenHost ? registrableDomain(writtenHost) : null;
  // A held text that cannot be parsed is no domain: a record holding only
  // such texts has none to contradict the write with.
  const held = (org: AffinityOrganisation) =>
    [org.domain, ...(org.domains ?? [])].flatMap((text) => {
      const host = text ? domainHost(text) : null;
      return host ? [host] : [];
    });
  const holdsHost = (org: AffinityOrganisation) => writtenHost !== null && held(org).includes(writtenHost);
  const holdsParent = (org: AffinityOrganisation) => parent !== null && held(org).includes(parent);
  // The same comparison the domain rule uses. A name hit that holds a domain
  // the write does not is a different company of the same name (Apollo on
  // apollo.io is not Apollo on apollo.com), so its name does not make it exact.
  const contradictsWritten = (org: AffinityOrganisation) =>
    writtenHost !== null && held(org).length > 0 && !holdsHost(org) && !holdsParent(org);
  return { writtenName, writtenHost, parent, named, holdsHost, holdsParent, contradictsWritten };
}

/** The organisation one of the module's rules finds, or null, and the write
 *  creates. The rules, in order: a domain the organisation holds, compared
 *  without scheme, `www.`, trailing slash or case against every domain it has:
 *  the written host itself, else the written host's registrable parent
 *  (`app.acme.com` finds the company holding `acme.com`), never a sibling
 *  host on the same parent; then an exact name, case, padding and runs of
 *  white space ignored, of an organisation in the workspace. A global record
 *  is never found by its name alone: it shares that name with every company
 *  of that name. A name hit that holds a domain, none of them the written one,
 *  is not found: it is another company of the same name. More than one
 *  workspace organisation with that exact name refuses the write. */
async function findMatchingOrganisation(
  client: AffinityAPIClient,
  { name, domain }: { name: string; domain?: string | null },
): Promise<AffinityOrganisation | null> {
  const found = (rule: OrganisationRule | null, org: AffinityOrganisation | null) => {
    logger.info('[affinity.findMatchingOrganisation] decided', { rule, name, domain: domain ?? null, orgId: org?.id ?? null });
    return org;
  };
  const { writtenName, writtenHost, parent, named, holdsHost, holdsParent, contradictsWritten } = organisationRules({ name, domain });

  if (writtenHost) {
    // Affinity's search is a substring match on the stored domain, so the
    // parent finds both the host and the parent; the host alone misses a
    // company holding only the parent.
    const orgsByDomain = await client.findManyOrganisations({
      search: parent ?? writtenHost,
      includeGlobal: true,
    });
    const holders = orgsByDomain.filter(holdsHost);
    const heldDomain = holders.length > 0 ? writtenHost : (parent ?? writtenHost);
    const orgByDomain = theOneFitting({
      fitting: holders.length > 0 ? holders : orgsByDomain.filter(holdsParent),
      isGlobal: (org) => Boolean(org.global),
      describe: (org) => `id ${org.id} "${org.name}" (domain ${heldDomain})`,
      refusal: (count) => `${count} organisations in Affinity hold the domain "${heldDomain}", so the write cannot tell which one to change. Merge them in Affinity.`,
    });
    if (orgByDomain) return found('domain', orgByDomain);
  }

  // An empty name would search the whole workspace.
  if (!writtenName) return found(null, null);

  // One search answers both sets: Affinity's name search spans the workspace
  // AND its global dataset, each record flagged `global`. No early stop on
  // the first page: a second record of that name further on refuses.
  const orgsByName = await client.findManyOrganisations({ search: writtenName, includeGlobal: true });
  // A name hit that contradicts the written domain is not exact, so it takes
  // no part in the tie either; with FUZZY it reaches the judge as a near name.
  const orgByName = theOneFitting({
    fitting: orgsByName.filter(named).filter((org) => !contradictsWritten(org)),
    describe: (org) => `id ${org.id} "${org.name}"`,
    refusal: (count) =>
      writtenHost
        ? `${count} organisations in Affinity are named "${name}" and none holds the written domain; write a domain one of them holds.`
        : `${count} organisations in Affinity are named "${name}", so the write cannot tell which one to change. ` +
          'Write the Domain of the one you mean, and the write finds it by its domain.',
  });
  return orgByName ? found('exact workspace name', orgByName) : found(null, null);
}

/** The organisations whose name or domain contains `name`, for the judge:
 *  first every workspace company named exactly as written that holds other
 *  domains than the written one (the exact rule refused to adopt it, so only
 *  the judge can), then the workspace's other near names in Affinity's order,
 *  then the global ones, at most `limit`. The limit cuts the near names, never
 *  those companies: more of them than `limit` refuses the write. A global
 *  record is a candidate here, never a hit of its own: it shares its name with
 *  every company of that name. */
async function findNearOrganisations(
  client: AffinityAPIClient,
  { name, domain, limit }: { name: string; domain?: string | null; limit: number },
): Promise<AffinityOrganisation[]> {
  const { writtenName, named, contradictsWritten } = organisationRules({ name, domain });
  if (!writtenName) return [];
  const found = await client.findManyOrganisations({ search: writtenName, includeGlobal: true });
  const contradicting = found.filter((org) => named(org) && contradictsWritten(org));
  if (contradicting.length > limit) {
    const records = namedRecords(contradicting, (org) => `id ${org.id} "${org.name}"`);
    throw new AffinityAmbiguousMatch(
      `${contradicting.length} organisations in Affinity are named "${name}" and hold other domains than the written one, ` +
        `and the judge takes at most ${limit} candidates, so the write cannot offer them all. ` +
        'Write the Domain in unique by so the domain decides, or raise judge_candidates. ' +
        `They are: ${records}.`,
      contradicting.length,
      records,
    );
  }
  const rest = found.filter((org) => !contradicting.includes(org));
  return [...contradicting, ...rest.filter((org) => !org.global), ...rest.filter((org) => org.global)].slice(0, limit);
}

export { AffinityAmbiguousMatch, AffinityUnsearchableKey, findMatchingOrganisation, findNearOrganisations, normalizeEmail, ownsEmail, plainName, splitNameByLastToken, theOneFitting };
