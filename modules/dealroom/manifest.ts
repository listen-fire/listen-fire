// Dealroom's manifest: what the host's catalog, editor, handbook and checker
// read about the adapter, construction-free. Data only, so a host can list
// Dealroom without loading the adapter.

import type { AdapterManifest } from 'movement-engine/public/adapter';

import {
  DEALROOM_ADAPTER_TYPE,
  DEALROOM_COMPANY_INDUSTRIES_FIELD,
  DEALROOM_COMPANY_LOCATIONS_FIELD,
  DEALROOM_FUNDING_ROUNDS_COLLECTION,
  DEALROOM_FUNDING_ROUND_DISPLAY_NAME,
} from './types';

const DEALROOM_HANDBOOK_CONTENT = `Dealroom is a database of \`Companies\`, \`Investors\`, \`People\` and \`Funding Rounds\`, with the links between them. It is read-only: look something up by name or domain, walk out to what it is connected to, and react to new rounds.

### looking something up

\`\`\`
company = first(dealroom-[c:Companies WHERE c.Website == "acme.com"]->)
\`\`\`

A domain is the surest way to land on one company; a \`Name\` equality is an exact-name search and \`Text.includes(c.Name, …)\` is a fuzzy one. Filter on \`Website\`, the domain on its own — \`Website URL\` holds the full URL and is applied after the fetch. Dealroom takes part of the WHERE itself and the rest is applied to what comes back, so the result is the same either way — only the amount fetched changes. What reaches Dealroom on \`Companies\`: \`Name\`, \`Website\`, \`Industries\`, \`Tags\`, \`Growth Stage\`, \`Company Status\`, \`HQ City\`, \`HQ Country\`, \`Total Funding\` and \`Launch Year\` bounds, and lower bounds on \`Last Updated\` and \`Created At\`. \`Investors\` takes \`Name\`, \`Website\`, \`Investor Type\`, \`Investment Stages\`, \`Industry Experience\` and the HQ location; \`People\` takes \`Name\`, \`Website\`, \`Gender\`, \`Backgrounds\`, the HQ location and flags like \`Is Strong Founder\`; \`Funding Rounds\` takes \`Round\`, \`Date\` bounds, \`Amount\` bounds and \`Is Verified\`.

An \`ORDER BY\` on \`Name\`, \`Total Funding\`, \`Last Updated\` or \`Created At\` reaches Dealroom's own sort, so \`LIMIT 5\` is one page rather than a scan when Dealroom applies every test of the WHERE exactly: \`==\` or \`IN\` on a stage, a status, a type, a gender or a round, \`==\` on a flag, and a \`Launch Year\` bound with \`>=\`, \`<=\` or \`==\`. Dealroom matches the other tests more loosely (an industry also finds its sub industries), so with any of them, or a \`NOT\` or an \`OR\`, Listen-Fire applies the test itself and keeps the first five. Ordered by \`Created At\`, newest first, the walk reads 100 companies at a time and stops once it has five:

\`\`\`
newest = dealroom-[c:Companies WHERE List.includes(c.Industries, "fintech") ORDER BY c.\`Created At\` DESC LIMIT 5]->
\`\`\`

In any other order it reads every match first. A walk that reads past 10,000 results stops with an error rather than a short answer — narrow it, write its tests in a form Dealroom applies, or order it by \`Created At\`, newest first.

### walking out from a company

\`\`\`
company-[r:\`Funding Rounds\`]-> { … }
company-[i:Investors]-> { … }
company-[t:Team WHERE t.\`Is Founder\` == true]-> { … }
\`\`\`

Each of these is the FULL list from its own endpoint, not the five that ride the company record. \`Similar Companies\` is Dealroom's own "companies like this one".

Give every fold over a Dealroom walk — \`Text.join\`, \`first\`, \`List.last\`, \`LIMIT\` — an explicit \`ORDER BY\`, since Dealroom hands a walk back in no inherent order:

\`\`\`
rounds = Text.join(company-[r:\`Funding Rounds\` ORDER BY r.Date DESC]->.Round, ", ")
\`\`\`

\`Team\` lands on a membership rather than the person: \`Titles\`, \`Is Founder\`, \`Is Executive\`, \`Is Partner\`, \`Past\`, \`Start Year\` and \`End Year\` are facts about the pair. \`Person\` from there is the full profile, and costs a fetch.

An \`Investor\` walks to \`Investments\`, \`Funding Rounds\`, \`Co-Investors\`, \`Funds\` and \`Team\` the same way. A person walks to \`Companies\` — that one rides the person's own record, so it costs nothing and carries the summary fields rather than the full company.

### rounds

A round's \`Company\` is who raised. Its \`Investors\` are participations, not backers themselves: \`Lead\` is a fact about the pair, and \`Investor\` from one is the full record. \`Unknown Investors\` are names Dealroom has no record for, so they are NOT on \`Investors\`.

\`Date\` is the round's year and month as a date — Dealroom records no day, so every round in a month reads as the first of it.

### listening — a new round

\`\`\`
listen to dealroom-[r:\`Funding Rounds\` WHERE r.Round IN ["SERIES A"] AND List.includes(r.\`Company Locations\`, "Germany")]-> fire triage
\`\`\`

A listen on \`Funding Rounds\` fires once per round Dealroom RECORDED since the last look, ten minutes or so behind (\`pollEvery\` in lf.yaml changes the ten minutes for the connection). The FIRST look sets the mark and delivers nothing, so going live never replays the back catalogue — walk \`Funding Rounds\` when you want history. \`Round\`, \`Company Industries\` and \`Company Locations\` (the industries and the cities and countries of the company that raised) narrow delivery at Dealroom, and any other field of the round narrows too (\`r.Amount >= 5000000\`). Listens on one connection with the same WHERE share one poll. A round that is corrected afterwards does not fire again: recording is the only "new since" Dealroom offers.

### what is deliberately not here

Universities and alumni, news feeds, traffic and social analytics, the bulk and dump exports, the filter catalogues, the location lookup, the removed-entity and GDPR logs, and the "tell Dealroom about a company it is missing" endpoint are each one endpoint away and not surfaced — say so rather than working around them. Nothing is writable: Dealroom is a database you read.`;

// A 0.12 `listen to dealroom { rounds, industries, hq_locations }` (its one
// event, `funding_round`, named or not) is a listen on `Funding Rounds` with
// that WHERE (`listen-fire upgrade`).
const FUNDING_ROUNDS_BECOME = {
  path: [DEALROOM_FUNDING_ROUNDS_COLLECTION],
  aliases: ['r'],
  paramFrom: DEALROOM_FUNDING_ROUND_DISPLAY_NAME,
  keys: {
    rounds: { hop: 0, field: 'Round', op: 'in' as const },
    industries: { hop: 0, field: DEALROOM_COMPANY_INDUSTRIES_FIELD, op: 'contains' as const },
    hq_locations: { hop: 0, field: DEALROOM_COMPANY_LOCATIONS_FIELD, op: 'contains' as const },
  },
};

/**
 * Static manifest. A polled source with no write surface at all — Dealroom's
 * only mutating endpoint asks their team to research a company it is missing,
 * which is a support request rather than a record write.
 */
export const DEALROOM_MANIFEST: AdapterManifest = {
  adapterType: DEALROOM_ADAPTER_TYPE,
  displayName: 'Dealroom',
  website: 'https://dealroom.co',
  category: 'CRM',
  description:
    'Dealroom is a database of startups, investors, founders and funding ' +
    'rounds. Look a company or investor up by name or domain, walk to its ' +
    'rounds, backers and team, and run when a new round is recorded.',
  authoringHints:
    'Dealroom is read-only — there is no write surface. Land on one company by ' +
    'Website (the domain on its own) rather than Name; Website URL holds the ' +
    'full URL and filters after the fetch. A root walk with no WHERE covers the ' +
    'corpus and fails at the 10,000-result ceiling, so narrow it or give it a ' +
    'LIMIT. Every fold over a Dealroom walk — Text.join, first, List.last, LIMIT — ' +
    'needs an explicit ORDER BY on the hop, as in -[r:Rounds ORDER BY r.Date DESC]->. ' +
    'Team memberships and a round’s investors are nodes in their own right ' +
    'because the titles and the lead flag belong to the pair; walk Person or ' +
    'Investor from one for the full record, at the cost of a fetch. A listen on ' +
    'Funding Rounds fires on rounds Dealroom recorded since the last poll, and the first poll ' +
    'delivers nothing. Narrow it with Round, Company Industries and Company ' +
    'Locations in the listen’s WHERE.',
  handbookSection: {
    title: 'Dealroom: companies, investors, rounds',
    content: DEALROOM_HANDBOOK_CONTENT,
  },
  triggerExpectation:
    'Fires once per funding round Dealroom RECORDED since the last poll ' +
    '(`created_utc`; every ten minutes, and lf.yaml `pollEvery` changes it): ' +
    'a listen on the `Funding Rounds` edge. Round, Company Industries and ' +
    'Company Locations narrow it at Dealroom. The first poll sets the cursor and delivers nothing, so going ' +
    'live never replays the back catalogue. A round that is edited afterwards ' +
    'does NOT fire — Dealroom offers no changed-since mark other than ' +
    'recording. Companies, investors and people do not fire at all; the same ' +
    'question is a root walk with a `Created At` lower bound.',
  supportedTriggers: ['poll'],
  methods: ['listEntryPoints', 'describe', 'edgesFrom', 'getFieldValue', 'getRelated', 'iterateRelatedPage', 'readRecord'],
  requiredCredentialType: 'DEALROOM',
  listenSettingsBecome: {
    ...FUNDING_ROUNDS_BECOME,
    // 0.12 took `events: ["funding_round"]`, its one event.
    byEvent: { funding_round: FUNDING_ROUNDS_BECOME },
  },
  triggerKinds: ['DEALROOM'],
  vocabulary: {
    // Dealroom's mark: the bars and the D of its logo, without the tile, as one filled path.
    icon: {
      d: 'M17,38.2v-17h6.21v17Zm14,0H24.82V15.07h7.87q5.56,0,8.6,2.85t3,8.23c0,3.85-1.06,6.83-3.19,8.91s-5.11,3.13-9,3.14ZM31,33.07h1.3a5.05,5.05,0,0,0,4.17-1.65,8,8,0,0,0,1.33-5.05,7.34,7.34,0,0,0-1.26-4.72,4.66,4.66,0,0,0-3.82-1.53H31ZM9.15,38.2V27.55h6.21V38.2Z',
      fill: true,
      viewBox: '8.4 14.3 36.6 24.6',
    },
    eventPhrase: {
      default: [{ template: 'When Dealroom records a new funding round' }],
    },
  },
};
