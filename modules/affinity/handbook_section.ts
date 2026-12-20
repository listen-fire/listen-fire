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

A write finds the record it changes with Affinity's own rules, so it needs no \`unique by\`:

\`\`\`
company = write crm-[:Organization]-> { Name: "Veltha", Domain: "veltha.example" }
founder = write crm-[:Person]-> { \`First name\`: "Ada", \`Last name\`: "Veltha", Email: "ada@veltha.example" }
\`\`\`

A \`unique by\` on a company or a person names fields Affinity can search: \`unique by (Name)\` or \`unique by (Domain)\` for a company, \`unique by (Email)\` or \`unique by (\`First name\`, \`Last name\`)\` for a person. Any other field, such as \`HQ\`, fails the run by name before a request is sent. The rules below use the Name, Domain, Email and names the write carries, whichever of them \`unique by\` lists.

A \`match\` on a company or a person must name a \`unique by\`, or \`check\` refuses it (\`MOV_MATCH_NO_IDENTITY\`):

\`\`\`
company = match crm-[:Organization]-> { unique by (Domain), Domain: "veltha.example" }
\`\`\`

The rules run in this order, and the first that finds a record decides:

- A domain finds the company that holds it, or the company that holds its parent domain, compared without scheme, \`www.\`, trailing slash or case: \`https://www.acme.com/\` and \`app.acme.com\` find the company holding \`acme.com\`.
- A \`www.\` difference is the same domain: a write of \`acme.com\` finds the company stored as \`www.acme.com\`.
- A domain never finds a company through another site on the same host: \`acme.substack.com\` does not find the company holding \`other.substack.com\`.
- A company that is only on Affinity's global list is found by its domain, and never by its name alone: \`{ Name: "Acme" }\` creates a company in your workspace even when the global list has an \`Acme\`.
- A name finds a company in your workspace whose name is exactly the written one, with case, outer spaces and doubled spaces ignored and punctuation counted: \`acme\`, and \`Acme\` with a space after it, find \`Acme\`, and \`Acme Ltd\` does not find \`Acme Ltd.\`.
- A name does not find a company that holds other domains and not the written one: \`{ Name: "Apollo", Domain: "apollo.com" }\` does not find the \`Apollo\` that holds \`apollo.io\`. With \`FUZZY Name\` that company goes to the judge with the near names; without it the write creates a new company. A company with no domain, or a write with no domain, finds by name as before. If more companies than \`judge_candidates\` carry that exact name with other domains, the write fails and says so, and the judge is not asked: put the Domain in \`unique by\` so the domain decides, or raise \`judge_candidates\`.
- An email finds the person who holds it, case ignored, whether it is their primary email or another one.
- A first name and a last name find the person with exactly that first name and that last name, each compared on its own, case counted, outer spaces and doubled spaces ignored; a first name alone finds a person with no last name. When the write carries an email and that person holds only other emails, the write creates.
- Anything else creates a new record: with \`Acme Limited\` in the workspace, \`{ Name: "Acme Ltd" }\` creates a second company. To send near names to a model instead, see the next section.

When more than one record fits a rule, the write prefers one in this order: your own record over one only on the global list, then a person who holds the email as their primary email over one who holds it as another email. If more than one record is still left, the write is refused and the text names up to five of them, so you can merge them in Affinity:

\`\`\`
2 organisations in Affinity hold the domain "acme.com", so the write cannot tell which one to change. Merge them in Affinity. They are: id 11 "Acme" (domain acme.com); id 12 "Acme Inc" (domain acme.com).
\`\`\`

Two companies named \`Acme\` refuse \`{ Name: "Acme" }\`: write the domain. Two people with one name refuse a write by name: write the email. A \`match\` that finds more than one record fails the run the same way.

A write that finds an existing company or person does not rename it, and fills a company's domain only when it holds none. Two runs that write the same record at the same moment can both create it, unless the write names \`unique by\`.

How far each search reads: every record Affinity holds for the name, domain or email, 500 at a time, and only a record that fits the rules above counts, so \`ge.com\` finds the company holding \`ge.com\` among the many whose domain contains it. A search that has read 5000 records with more to come refuses the write by name, and nothing is written: name a narrower \`unique by\` (the domain or the email), or raise the setting \`search_records\`: \`listen-fire connect @lf/affinity --setting search_records=20000\`. A value that is not a whole number of at least 1 fails a write that searches. One search is at most 10 requests at the default (5000 records, 500 a request). A write searches by domain or email, then by name, and with \`FUZZY\` for near names, so finding one company or person takes at most 30 requests. A write that finds nothing and creates searches by domain or email and by name once more, so it takes at most 50 requests (40 without \`FUZZY\`). A field that names a person or a company by name searches for it too, at most 10 more. \`search_records=1000\` lowers these to 2, 10 (8 without \`FUZZY\`) and 2.

**Matching a near name.** \`unique by (FUZZY Name)\` on a company, or \`unique by (FUZZY \`First name\`, FUZZY \`Last name\`)\` on a person, sends near names to the host's judge when the rules above find nothing:

\`\`\`
company = write crm-[:Organization]-> { unique by (FUZZY Name), Name: "Velth" }
\`\`\`

The write goes in this order:

- The rules above run first. A record they find is adopted with no judge: \`Veltha\` written as \`veltha\`, or with a \`www.\` domain, is found and updated.
- When no rule finds a record, Affinity is searched for names that contain the written one: \`Velth\` finds \`Veltha\` and \`Veltha Global Holdings\`, and \`Veltha Ltd\` does not find \`Veltha\`. Your own companies come first, then the global ones, in Affinity's order.
- At most 10 of them go to the judge. A whole number of at least 1 in the setting \`judge_candidates\` changes that, with no upper limit: \`listen-fire connect @lf/affinity --setting judge_candidates=25\`. A value that is not a whole number fails only a write that reaches this search.
- The judge sees each candidate's fields and the record you wrote. A company's fields are \`Name\`, \`Domain\`, \`Domains\` and \`Global\` (whether it is only on Affinity's global list). A person's are \`First name\`, \`Last name\`, \`Full name\`, \`Email\` and \`Emails\`, so a person's email addresses go to the model.
- The judge picks one candidate, which the write updates, or none, which creates a new record. A company only on Affinity's global list is adopted only when the judge picks it, or when its domain is the written one.
- With no judge configured, or one that is down, the write creates a new record.
- A failed search fails the write; it never reads as "nothing found".

\`Full name\` is read only: a program reads it and filters by it, and a write names \`First name\` and \`Last name\`, in what it sets and in what it matches by (\`\`write crm-[:Person]-> { \`First name\`: "Jane", \`Last name\`: "Doe" }\`\`). A name is searched as written, outer spaces removed, so a title or letters after it make it a different name. A location field takes a record of \`street_address\`, \`city\`, \`state\`, \`country\` and \`continent\`, each optional: \`HQ: { city: "London", country: "United Kingdom" }\`; text is refused before that write changes anything, and earlier writes of the run stand. The same goes for any value a field cannot take: an option a ranked dropdown does not have (one added in Affinity since the module last read the field list is found), text that is not a number or a date, a list's field written on the company rather than its entry on that list. A field written as \`null\` or \`""\` is cleared. A note with empty \`Content\`, and a write along \`Files\` with no \`File\`, fail and write nothing.

A write is several requests: the record, its fields, its links. If one fails after an earlier one was done, the write fails as one that may have been applied, and the text lists what Affinity had done, by record id, so you can check those records before running it again.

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
company = match crm-[:Organization]-> { unique by (Name), Name: lead.company }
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
  owner = match entry-[:Owners]-> { unique by (Email), Email: o.email }
  if (owner != null) { link entry-[:Owners]-> owner }
}
\`\`\`

\`entry\` is the handle the write above handed back, and it stands on the list it named — so that list's own relationships (\`Owners\`, \`Scouted By\`) are reachable from it for \`match\` and \`link\`, and nothing else's are. A custom field that points at people or companies can be written, matched and linked but not read: \`check\` refuses a walk along one (\`entry-[:Owners]->.Name\`) as write only.

Affinity decides who a person is itself, so the \`match\` body is only what it looks them up by, an email or a first and last name: nobody is created, and nothing about the person found is changed. Somebody who cannot be found is absent, so guard the link (\`if (owner != null)\`); walking a list of emails then attaches the ones that resolve. \`unlink\` takes one back off; severing what was never there does nothing.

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
