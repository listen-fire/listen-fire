// Affinity's conceptual authoring documentation — what an author should know
// about Affinity BEFORE instantiating it. Assembled into the automation
// handbook as the `system:affinity` chapter, and bound by the same contract as
// every hand-written chapter (consumer-neutral prose, no internal vocabulary).
//
// Two things worth teaching here: who a company or a person write lands on,
// and that a list is a TYPE: naming the list on the write decides what the row
// can carry, and the handle the write hands back stands on that list — which
// is what makes its relationships reachable.

import type { AdapterManifest } from 'movement-engine/public/adapter';

type HandbookSection = NonNullable<AdapterManifest['handbookSection']>;

export const AFFINITY_HANDBOOK_SECTION: HandbookSection = {
  title: 'Affinity — companies and people, lists, and the people attached to a row',
  content: `## Affinity — companies and people, lists, and the people attached to a row

### writing-a-company-or-a-person

Affinity decides which record a company or a person is, so a write names no \`unique by\`:

\`\`\`
company = write crm-[:Organization]-> { Name: "Veltha", Domain: "veltha.example" }
founder = write crm-[:Person]-> { \`First name\`: "Ada", \`Last name\`: "Veltha", Email: "ada@veltha.example" }
\`\`\`

The module finds the record by its own rules, in this order:

- A domain finds the company that holds it, or the company that holds its parent domain, compared without scheme, \`www.\`, trailing slash or case: \`https://www.acme.com/\` and \`app.acme.com\` find the company holding \`acme.com\`.
- A domain never finds a company through another site on the same host: \`acme.substack.com\` does not find the company holding \`other.substack.com\`.
- A name finds a company in the workspace whose name is exactly the written one, case ignored, spaces and punctuation counted: \`acme\` finds \`Acme\`, and \`Acme Ltd\` does not find \`Acme Ltd.\`.
- An email finds the person who holds it, case ignored.
- A first and last name find the person of exactly that name, unless the write carries an email and that person holds only other emails: then the write creates.
- More than one record fitting the rule that decides refuses the write, saying what to add: two companies named \`Acme\` refuse \`{ Name: "Acme" }\`, so write the domain; for two people, write the email.
- A \`match\` by a name that more than one record has fails the run with the same refusal: add the domain, or for a person the email, so one is found.
- When two companies hold the same domain, the write lands on whichever one Affinity's search returns first.
- The name search reads the first 500 results Affinity returns for a name.
- Anything else creates a new record: with \`Acme Limited\` in the workspace, \`{ Name: "Acme Ltd" }\` creates a second company. A company of the same name in Affinity's global data is not used either.

\`Full name\` is read only: a program reads it and filters by it, and a write names \`First name\` and \`Last name\`, in what it sets and in what it matches by (\`\`write crm-[:Person]-> { \`First name\`: "Jane", \`Last name\`: "Doe" }\`\`). A name is searched as written, so a title or letters after it make it a different name. A location field takes a record of \`street_address\`, \`city\`, \`state\`, \`country\` and \`continent\`, each optional: \`HQ: { city: "London", country: "United Kingdom" }\`; text is refused before that write changes anything, and earlier writes of the run stand.

A name or a place that arrives as loose text is cleaned by extraction before the write:

\`\`\`
node PersonName: "the person's name, without titles or letters after it" {
  first: <text> "the given name"
  last: <text> "the family name"
}

name = extractOne([message.Body], PersonName)
write crm-[:Person]-> { \`First name\`: name?.first ?? "", \`Last name\`: name?.last ?? "" }
\`\`\`

A program that must not create a record reads first and decides:

\`\`\`
company = match crm-[:Organization]-> { Name: lead.company }
if (company != null) {
  write company-[:Notes]-> { Content: lead.summary }
}
\`\`\`

Adding a company to a list is a write along that company's \`List Entries\` edge, with the list named in the body. Naming it is what decides everything else: a list's own fields — a stage, a score, whoever looks after it — belong to that list and to no other, so the list you name is the surface the rest of the write is checked against.

### adding-a-record-to-a-list

\`\`\`
entry = write company-[:\`List Entries\`]-> {
  listName: "Priority Accounts"
  \`Stage Order\` ?: "New"
  Status ?: "Open"
}
\`\`\`

\`listName\` is the list's own name, written as a fixed value rather than computed. Fields are spelled the way that list shows them, with no list name in front.

Reading a company's entries narrows by list in the WHERE: testing \`listName\` there makes them that list's entries, so the list's own fields can be tested beside it, in a block or inside \`exists(…)\`:

\`\`\`
open = exists(company-[e:\`List Entries\` WHERE e.listName == "Priority Accounts" AND e.Status == "Open"]->)
\`\`\`

A company sits on a list once, so the row is identified by the pair — the company, and the list. Running this again updates the row already there: \`?:\` fills only what is still empty, and a value that has not changed is not written at all.

### attaching-people-to-a-row

A list field holding people is a relationship, so it is asserted rather than set. \`match\` finds somebody who already exists, and \`link\` points the field at them:

\`\`\`
d-[o:owners]-> {
  owner = match entry-[:Owners]-> { Name: o.name }
  if (owner != null) { link entry-[:Owners]-> owner }
}
\`\`\`

\`entry\` is the handle the write above handed back, and it stands on the list it named — so that list's own relationships (\`Owners\`, \`Scouted By\`) are reachable from it for \`match\` and \`link\`, and nothing else's are. A walk that reads one (\`entry-[:Owners]->.Name\`) fails the run, since Affinity's custom references cannot be walked yet.

Affinity decides who a person is itself, so the \`match\` body is only what it looks them up by: nobody is created, and nothing about the person found is changed. A near name finds nobody, as for a write. Somebody who cannot be found is absent, so guard the link (\`if (owner != null)\`); walking a list of names then attaches the ones that resolve. \`unlink\` takes one back off; severing what was never there does nothing.

### listening-to-a-list

A list's entries announce their changes on their \`Changes\` edge, so a deal moving stage is a listen on the deal list's entries, narrowed to changes of that one field:

\`\`\`
function moved(c: <crm-[:\`List Entry Change — Master Deals List\`]->>) {
  c-[e:\`List Entry\`]-> {
    return e.Status
  }
}

listen to crm-[:\`List Entry — Master Deals List\`]->-[c:Changes WHERE c.Field == "Status"]-> fire moved
\`\`\`

\`Kind\` says what happened (\`created\`, \`updated\`, \`deleted\`); a field's value set, changed or cleared is \`updated\`, with \`Field\` naming the field the way the list shows it and \`Field Change\` saying which (\`set\`, \`changed\`, \`cleared\`). Organizations, people and opportunities have \`Changes\` too, and an opportunity list's entries have its columns. Walk the change's \`List Entry\` (\`Organization\`, …) for the record as it is now. The same change delivered twice runs once.

A change holds the field's value too, as the record holding only that field: \`Current\` is the value set or changed to, \`Previous\` the value cleared, each read with \`.\` once tested present and checked against the field:

\`\`\`
listen to crm-[:\`List Entry — Master Deals List\`]->-[c:Changes WHERE exists(c.Current) AND c.Current.Status == "Passed"]-> fire passed
\`\`\`

Affinity does not send the value a change replaced, so a filter reading \`Previous\` on a \`changed\` change cannot be judged, and the listen says so rather than run. An organization's own update, not a field's, is the one with no \`Field Change\`: \`c.Kind == "updated" AND c.\`Field Change\` == null\`.

### Common mistakes

- **Writing one block per name.** A name is a value like any other — walk the names you have and \`match\`, guard and \`link\` inside the walk.
- **Computing the list name.** The list decides which fields exist, so it has to be known while the program is being written, not while it runs.`,
};
