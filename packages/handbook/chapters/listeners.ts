import type { Chapter } from '../types';

export const listeners: Chapter = {
  id: 'listeners',
  title: 'Listeners — how an automation is triggered',
  content: `## Listeners — how an automation is triggered

Use \`listen\` to say when an automation runs. Everything that starts a run — a live event, a schedule's tick, a person clicking "Run now" — arrives through a \`listen\` line.

### listen

\`\`\`
inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme

listen as "Deal intake" to inbox-[e:Emails WHERE e.Key == "deals"]-> fire Intake {
  write crm-[:Companies]-> {
    unique by (FUZZY Name)
    Name: e.Subject
  }
}
\`\`\`

- A listen is a traversal from a connection (\`inbox\`), never the adapter, ending on an edge its system announces arrivals on (\`-[e:Emails]->\`). Each system's chapter names those edges.
- \`fire Name { … }\` declares the function the listen runs, once per arrival. The last hop's alias (\`e\`) is what landed, typed by the path. An earlier hop's alias is not in the block.
- \`as "…"\` labels the listen in run history and lists.
- To run one function from several listens, declare it with \`function\` and \`fire\` it by name:

\`\`\`
function \`Intake\`(m: <inbox-[:Emails]->>) { … }

listen as "Deal intake"  to inbox-[e:Emails WHERE e.Key == "deals"]->  fire \`Intake\`
listen as "Intro intake" to inbox-[e:Emails WHERE e.Key == "intros"]-> fire \`Intake\`
\`\`\`

- A fired function's one parameter is typed by what lands, addressed from the connection: the edge (\`<inbox-[:Emails]->>\`) or the record type (\`<chat-[:Interaction]->>\`). Where what lands may be one of several record types (a listen through a person-or-company's notes, each landing on its own type), the parameter takes each of them: \`<crm-[:Memo]-> | crm-[:Remark]->>\`. Where two bases hold a record type of one name, write the walk to the one you mean (\`<pipeline-[b:Bases WHERE b.Name == "Ops"]->-[:Deals]->>\`).
- Schedules are \`cron-[t:Ticks WHERE t.Schedule == "0 9 * * 1-5" AND t.Zone == "Europe/London"]->\`, and ad-hoc runs — "Run now", pasted text, uploaded files — are \`manual-[:Invocations]->\`; each has its own chapter.

Saving the file registers its listeners; if one can't go live, the save says so.

### where-a-filter-is-judged

A listen may filter any hop: \`chat-[ch:Channels WHERE ch.Name == "deals"]->-[m:Messages WHERE Text.includes(m.Message, "intro")]->\`. A \`WHERE\` reads only its own hops, literals and pure calls — never a name a run holds or another walk. A call is pure when it reads no clock, model or source: a built-in such as \`Text.regexExtract\`, or a host's function that declares itself pure (*who-acted*). Each part of it is judged in one of three places:

- **By the system**, which sends only what matches, as it does for a read.
- **On arrival**, against the record that landed and the records it carries: a Slack message carries its channel, a press its channel and message. Each system's chapter says what its arrivals carry.
- **By listing**, for an earlier hop the arrival does not carry: the host lists the records that match and watches only those. It lists them again on the system's cadence (on a change the system reports, or on an interval its chapter states). Between two listings, a record renamed out of the filter still fires, and one renamed in does not yet.

A filter on a hop that arrivals do not carry and that is not cheap to list is refused when you save, with the way out: filter on what arrives, or wait on one record in a run.

\`listen-fire listens\` shows each listen: how each hop's filter is honoured (\`arrival\`, \`resolved\`, \`unfiltered\`), what it watches, and whether it is ok or paused.

### edges-that-need-a-filter

Some edges span far more than one listen should hear: every schedule (\`Ticks\`), every team's mail (\`Emails\`). A listen on one names the values it wants on the field the system narrows it by, with \`==\` or \`IN [ … ]\` and literals: \`t.Schedule == "0 9 * * 1"\`, \`e.Key == "deals"\`. Without that the save is refused, showing the filter to write.

### shared-polls

Listens on one connection and edge with the same filter share one poll or one webhook. A polled system (Granola, Gmail) is polled at the interval its edge declares; a deployment sets another per connection (\`pollEvery\` in \`lf.yaml\`), and a listen sets none.

### loops

A run's writes can fire more runs: a two-way sync hears its own write come back, and two automations can feed each other. The host breaks every loop:

- An arrival on a record a run wrote shortly before (\`loopWindow\` in \`lf.yaml\`, 20 seconds by default) continues that run's chain.
- The listen whose arrival would make a chain longer than \`loopDepth\` runs (10 by default) is paused, by name. While paused, its arrivals are counted and not run; \`listen-fire listens resume <file>:<movement>\` lets it fire again, and the held arrivals stay unrun.
- A write that would change nothing is not sent where the system reads the record back, so a sync's echo writes nothing and its chain ends.

Filter a sync's listen to the fields it copies (\`c.Field == "Name"\`), so its other writes never fire it.

### an-arrival-not-judged

A listen that cannot tell whether an arrival fires it — its filter reads a field the system could not give — runs nothing for it, while the arrival's other listens run as usual. The host reports it on the system's \`Events\` as \`Arrival Not Judged\`, with the listen and the delivery:

\`\`\`
listen to system-[e:Events WHERE e.Kind == "Arrival Not Judged"]-> fire \`Report Unjudged\` { … }
\`\`\`

Once the system answers again, \`listen-fire listens replay <file>:<movement> --delivery <id>\` puts that delivery through that listen alone. A listen that ran the arrival before runs nothing; \`--force\` runs it again.

### waiting-in-a-fired-run

- \`await new x-[:E]->\` counts from when \`x\` entered the run. The record that started the run, and each record its arrival carried, entered at delivery; a record the run steps to entered at that step. The arrival that started the run never answers it.
- Race every wait on a person or a system with a \`sleep\`: a record deleted while a run waits on it leaves the wait waiting.
- \`listen to system-[e:Events WHERE e.Kind == "Wait Lost Its Record"]-> fire \`Report Lost Wait\` { … }\` hears each wait whose record was deleted.

### who-acted

A module publishes who acted as a **claim**: a field of what landed whose type carries a brand, \`text & Brand<"claim:email/address">\`. A module publishes a claim only when it vouches for it.

- Slack: \`User Email\` on a message and a reaction, \`Pressed By Email\` on a press.
- WhatsApp: \`Sender Phone\` (\`+447700900123\`). Granola: \`Note Owner Email\`. Attio: \`Changed By\`, a workspace member's id.
- Email publishes none. Its \`From\` is plain text anyone can forge.

What a claim means to the team is a **host function**'s answer. A host offers functions as a plugin package, imported like any plugin, and a listen's filter may call one that is pure. This example uses one host's package, the platform's \`@lf-platform/team\`:

\`\`\`
import { \`@lf-platform/team\` as team } from plugins
slack = connect \`@lf/slack\` using team_workspace

listen to slack-[ch:Channels WHERE ch.Name == "dealflow"]->-[m:Messages WHERE m.\`User Email\` != null AND team.isMember(m.\`User Email\`)]-> fire Acknowledge {
  write m-[:Reactions]-> { Emoji: "eyes" }
}
\`\`\`

- Which functions exist is the host's choice. The platform's \`@lf-platform/team\` offers \`isMember(claim)\` and \`userFor(claim)\`; \`listen-fire\` alone offers none.
- A function takes the claim it matches. Plain text where a claim is wanted is refused, so a \`From\` line cannot be passed to \`isMember\`.
- A function may answer a record, or none. Read its field with \`?.\`: \`m.\`User Email\` != null AND team.userFor(m.\`User Email\`)?.Level == "admin"\`. Without the \`?\` it is refused, since the answer may be none.
- Write the checks that need no host first. The host is called only for a sender the cheaper terms let through, and each answer is kept.
- When the host cannot be reached, the arrival waits unjudged and nothing runs until it is judged.
- To keep a listen off the app's own posts, add \`AND NOT m.\`Sent By This App\`\` (Slack).
- To limit by domain, read it off a claim: \`Text.regexExtract(m.\`User Email\`, "@([^@]+)$", 1) == "acme.com"\`. The match is exact (\`acme.com.evil.com\` is not \`acme.com\`).

A claim can be missing (a bot, a member with no address), so test it for null before passing it on, as above. \`team.isMember(m.\`User Email\`)\` alone is refused.

### inbound-mail

\`\`connect \`@lf/resend\` \`\` is inbound mail received through Resend. \`\`connect \`@lf/mailgun\` \`\` gives the same \`Emails\` edge for mail received through Mailgun.`,
  engineClaims: [
    {
      construct: 'fire Name { … } on a listen: the function it declares runs once per arrival, the last hop\'s alias typed by what lands',
      status: 'runs',
      probe: `
inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme

listen as "Deal intake" to inbox-[e:Emails WHERE e.Key == "deals"]-> fire Intake {
  write crm-[:Companies]-> {
    unique by (FUZZY Name)
    Name: e.Subject
  }
}
`,
    },
    {
      construct: "a host function in a listen's filter (a claim passed to team.isMember), the app's own posts left out",
      status: 'runs',
      probe: `
import { \`@lf-platform/team\` as team } from plugins
slack = connect \`@lf/slack\` using team_workspace

listen to slack-[ch:Channels WHERE ch.Name == "dealflow"]->-[m:Messages WHERE NOT m.\`Sent By This App\` AND m.\`User Email\` != null AND team.isMember(m.\`User Email\`)]-> fire Acknowledge {
  write m-[:Reactions]-> { Emoji: "eyes" }
}
`,
    },
    {
      construct: "a field of a host function's record answer in a listen's filter (team.userFor(…)?.Level)",
      status: 'runs',
      probe: `
import { \`@lf-platform/team\` as team } from plugins
slack = connect \`@lf/slack\` using team_workspace

function intake(m: <slack-[:Message]->>) {
  write m-[:Reactions]-> { Emoji: "eyes" }
}

listen to slack-[ch:Channels WHERE ch.Name == "dealflow"]->-[m:Messages WHERE m.\`User Email\` != null AND team.userFor(m.\`User Email\`)?.Level == "admin"]-> fire intake
`,
    },
    {
      construct: "a domain test off a claim with Text.regexExtract in a listen's filter",
      status: 'runs',
      probe: `
slack = connect \`@lf/slack\` using team_workspace

function intake(m: <slack-[:Message]->>) {
  write m-[:Reactions]-> { Emoji: "eyes" }
}

listen to slack-[ch:Channels WHERE ch.Name == "dealflow"]->-[m:Messages WHERE Text.regexExtract(m.\`User Email\`, "@([^@]+)$", 1) == "acme.com"]-> fire intake
`,
    },
    {
      construct: 'listen as "…" — two aliased lanes on one channel firing one movement',
      status: 'runs',
      probe: `
inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme

function \`Intake\`(m: <inbox-[:Emails]->>) {
  write crm-[:Companies]-> {
    unique by (FUZZY Name)
    Name: m.Subject
  }
}

listen as "Deal intake"  to inbox-[e:Emails WHERE e.Key == "deals"]->  fire \`Intake\`
listen as "Intro intake" to inbox-[e:Emails WHERE e.Key == "intros"]-> fire \`Intake\`
`,
    },
    {
      construct: 'a two-way sync whose listen takes only the fields it reads, so its own write does not run it again',
      status: 'runs',
      probe: `
crm = connect \`@lf/attio\` using acme

function \`Mirror Company\`(c: <crm-[:CompanyChange]->>) {
  c-[rec:Company]-> {
    write crm-[:Companies]-> {
      unique by (Name)
      Name: rec.Name
      Description: "Mirrored"
    }
  }
}

listen to crm-[:Companies]->-[c:Changes WHERE c.Field == "Name"]-> fire \`Mirror Company\`
`,
    },
    {
      construct: 'a record type written by its walk, where two bases each hold a table of one name',
      status: 'runs',
      probe: `
pipeline = connect \`@lf/bases\` using workspace

function \`Score\`(d: <pipeline-[b:Bases WHERE b.Name == "Ops"]->-[:Deals]->>) {
  return d.Amount
}
`,
    },
  ],
};
