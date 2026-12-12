// Airtable's conceptual authoring documentation — what an author should know
// about Airtable before listening to it. Assembled into the automation
// handbook as the `system:airtable` chapter, and bound by the same contract as
// every hand-written chapter (consumer-neutral prose, no internal vocabulary).
//
// The one thing worth teaching here is that a listen walks to the table it
// hears by name, and keeps walking there: a table renamed into the filter is
// heard from then on.

import type { AdapterManifest } from '@listen-fire/engine/public/adapter';

type HandbookSection = NonNullable<AdapterManifest['handbookSection']>;

export const AIRTABLE_HANDBOOK_SECTION: HandbookSection = {
  title: 'Airtable — listening to a table by name',
  content: `## Airtable — listening to a table by name

A listen on Airtable walks from the connection to a base, from the base to one of its tables, and ends on that table's \`Changes\`. Each hop is narrowed by its name, so the listen says which table it means the way a person would.

### listening-to-a-table

\`\`\`
listen to at-[b:Bases WHERE b.Name == "Finance"]->-[t:Tables WHERE t.Name == "Expenses"]->-[c:Changes WHERE c.Kind == "created"]-> fire review
\`\`\`

A change is one per row an edit touched, and says what happened to it: \`Kind\` is \`created\`, \`updated\` or \`deleted\`. \`c.Current\` is the row as the edit left it and \`c.Previous\` as it was before, every field by name; a created row has no \`Previous\`, and a deleted one neither. A field is read through a row only once the row is tested present: \`exists(c.Current) AND c.Current.Stage == …\`, or \`NOT exists(c.Previous) OR c.Previous.Stage != …\` (in a function, \`&&\`, \`||\` and \`!\`, or inside \`if (exists(c.Current)) { … }\`); \`c.Current.Stage\` alone is refused where it is written. A listen compares them, and each field is checked against the table's own: \`c.Current.Stge\` is refused too. \`c-[:Record]->\` is the row as it is now, read from Airtable when the function walks it; a listen's WHERE cannot walk it. A change's \`Changed Fields\` names the fields the edit touched (every field a created row was given, none for a deleted one), and its \`Base Id\`, \`Table Id\` and \`Record Id\` are Airtable's ids for the row's base, table and row, a deleted row's too.

### when-a-field-becomes-a-value

\`\`\`
function schedule(c: <hiring-[:\`Candidates Change\`]->>) {
  return c.Kind
}

listen to hiring-[t:Tables WHERE t.Name == "Candidates"]->-[c:Changes WHERE exists(c.Current) AND c.Current.Stage == "Interview" AND (NOT exists(c.Previous) OR c.Previous.Stage != "Interview")]-> fire schedule
\`\`\`

It fires when Stage comes to be Interview, by an edit or on a row created at it (no \`Previous\`), and never while it stays there. A listen narrowed to one table fires that table's changes (\`Candidates Change\`), whose rows are typed by the table's fields; a function over every table's changes (\`<hiring-[:Change]->>\`) takes them too, reading only what every row has.

A connection started at its base (\`\`connect \`@lf/airtable\` using … { base: "Hiring" }\`\`) begins at that base's tables, so its listens start at \`Tables\`.

### empty-cells

Airtable leaves an empty cell out of a row, so a field that can be empty may be absent: text of every kind, a number, a date, a single select, a collaborator, a formula, a rollup. Test it or give it a fallback before you use it (\`coalesce(r.Owner, "Unassigned")\`, \`r.Amount != null && r.Amount > 0\`). An unchecked checkbox reads \`false\`, a list field with nothing in it (a multiple select, attachments, linked rows) reads \`[]\`, and an autonumber, a count and the created time are always there.

### a-select-option-the-table-lacks

A write checks a select value written in the program against the field's choices when you save, as they were when the connection was last described. A value worked out while the run goes can be one the field lacks: a choice removed or renamed in Airtable since, one added to the field it was read from but not to the field it is written to, or text read from json, which has no choices of its own. Airtable then refuses the write, and the module reports it as \`UnknownOption\`, with the \`Field\` and the \`Option\`. Nothing is written, so a program may handle it. Here \`Leads.Phase\` offers the choices \`Stage\` does, so the program checks clean, and a lead whose \`Phase\` has since gained a choice reaches the handler:

\`\`\`
crm-[lead:Leads]-> {
  write crm-[:Companies]-> {
    Name:  lead.Lead ?? "unnamed"
    Stage: lead.Phase ?? "Open"
  } else (why) {
    write crm-[:Companies]-> {
      Name:  lead.Lead ?? "unnamed"
      Notes: "no \${why.Field} option \${why.Option}"
    }
  }
}
\`\`\`

Without \`else\` the run fails with Airtable's sentence.

### a-renamed-table

The bases and tables a listen names are looked up again whenever Airtable reports that a base's tables changed: a table renamed to "Expenses" is heard from that moment, and the one renamed away from it no longer is. Changes a table had before it matched are never replayed. \`listen-fire listens\` shows which tables a listen hears now and when they were last looked up.

### webhooks-per-base

Each base a listen reaches costs two Airtable webhooks, however many of its tables the listen hears: one for its rows, one for its tables' names. Airtable lets one connected app make only two webhooks on a base, so a second connection to the same base (another credential, or one started at the base beside one that walks to it) is refused by Airtable when it registers its own.
`,
};
