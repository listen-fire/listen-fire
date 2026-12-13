import type { Chapter } from '../types';

export const branching: Chapter = {
  id: 'branching',
  title: 'Branching — if, else, and type tests',
  content: `## Branching — if, else, and type tests

Act only under a condition with a plain \`if\` over an ordinary boolean expression — a field value, \`x != null\`, a combination with \`&&\`/\`||\`.

### conditions

\`\`\`
function \`Inbound Intake\`(msg: <inbox-[:Emails]->>) {
  if (Text.includes(msg.Subject, "order")) {
    write crm-[:Companies]-> { … }
  }
}
\`\`\`

No \`else\` means the other cases simply do nothing. A condition may read a value that might not be there — \`if (o.viable) { … }\` on an extracted \`<boolean>\`, or \`o.stage == "Seed"\` — and a missing one counts as false, in \`&&\`, \`||\`, \`!\` and \`? :\` alike. To choose between two values inside an expression, write \`cond ? a : b\`.

### narrowing

Narrow a source that may be several kinds with \`is\`, before you traverse it:

\`\`\`
function \`Route Change\`(ev: <crm-[:CompanyChange]->>) {
  if (ev is <crm-[x:CompanyChange WHERE x.Kind == "created"]->>) {
    ev-[rec:Company]-> {
      write rec { Description: "logged on creation" }
    }
  }
}
\`\`\`

A change stands for a creation, an update or a deletion; inside the arm \`ev\` is a *created* change, and the arm's code reads it as one. \`is\` is valid anywhere a boolean is; inside a walk's \`WHERE\` it is \`IS\`. If a record arrives without the field a test names, the run stops with that reason rather than picking a branch, so no arm ever runs against a record it can't identify.

A hop narrows from inside its \`WHERE\` the same way: testing a member's label (\`x.listName == "Deal Pipeline"\`) picks that member for the whole hop — see *blocks* in the traversal chapter.

An \`else\` narrows too: reaching it proves the record isn't what the arms above tested, so the else sees the kinds that are left, and an \`else if\` chain keeps eliminating down to one. Handle every kind and the final \`else\` has nothing left to reach — reading a field there is refused, which is how you find a branch that can't run.

A test can also name a **declared structure** instead of a kind: it holds when the record carries every field that structure declares, with a compatible type. A nested node never gates the test — a record with none of that relationship carries an empty set of them, and fits. Carrying more than the declaration is fine. It narrows exactly like the tests above: the arm keeps the kinds that fit, the \`else\` keeps the rest.

\`\`\`
node Contact {
  Name:  <text>
  Email: <text>
}

  if (rec is <Contact>) {
    write chat-[:Messages]-> { Message: "\${rec.Name} <\${rec.Email}>" }
  }
\`\`\`

A value that is one of several records narrows by comparing a field they all have with a text. The field is written text choices in each record, a different choice in each:

\`\`\`
type HoldKind = <"Hold">
type MoveKind = <"Move">

node Hold {
  Kind: <HoldKind>
  Rule: <text>
}

node Move {
  Kind: <MoveKind>
  From: <text>
}

function \`Describe\`(r: <Hold | Move>) {
  if (r.Kind == "Hold") {
    return "held by \${r.Rule}"
  } else {
    return "moved from \${r.From}"
  }
}
\`\`\`

- Inside the \`if\`, \`r\` is the records whose \`Kind\` may be \`"Hold"\`, so \`r.Rule\` reads. The \`else\`, and the code after an arm that returns or fails, hold the rest.
- \`!=\`, \`&&\`, \`||\`, \`!\` and a conditional (\`r.Kind == "Hold" ? r.Rule : ""\`) narrow the same way.
- A text no record admits (\`r.Kind == "Frozen"\`), or one an earlier test ruled out, is refused (\`MOV_ENUM_UNKNOWN_VALUE\`).
- \`is\` does not narrow a value that is one of several declared nodes.

Presence narrows the same way: \`== null\` / \`!= null\` settles whether a value that might be missing is there — see *values that may not be there* in the expressions chapter, and the guard below.

### guard-with-error

Stop a run with a reason instead of writing bad data — and settle what follows in the same line:

\`\`\`
function \`Notify Company Change\`(evt: <crm-[:CompanyChange]->>) {
  channel = only(chat-[ch:Channels WHERE ch.Name == "automation-alerts"]->)
  if (channel == null) { fail("channel not found") }

  # \`channel\` is a present record from here on — no further guard needed
  write channel-[:Messages]-> { Message: "…" }
}
\`\`\`

- \`fail("…")\` ends the run immediately with that message as its reason; nothing after it executes, and the message shows in run history so whoever reads the run knows what tripped the guard. Interpolate it to name the culprit: \`fail("unexpected record kind: \${rec.Type}")\`.
- Because that arm ends the run, reaching the next line proves the condition was false. So a guard clause narrows the *rest of the body*, not just an \`else\`: check what you need, bail with a reason if it's missing, then write the rest as if it were always there. Stack one guard per thing you need.
- \`only(<traversal>)\` over a bare path binds the found record itself, and the traversal might match nothing — so writing to it, linking off it, or reading a field off it is refused until a guard settles it.
- \`if (x != null) { … }\` narrows only **inside** that arm and closes at the brace. Reach for it when absence wants no special handling, and for a guard clause when absence should stop the run.

\`fail\` inside a traversal block ends the whole run, not that iteration — and writes already made stay made, in this run and earlier iterations. Guard before you write, not after.

### Pitfalls

- **A flag set inside a block to detect presence.** A binding means one thing everywhere it is visible, so re-using an outer name inside a block is refused when you save. Nothing needs the flag: the block already runs once per position and not at all when there are none, so the block itself *is* the "has one" branch; pair it with \`if (!exists(msg-[:Attachments]->)) { … }\` for "has none". \`count(…)\` for how many, \`exists(…)\` for whether-any.
- **Binding a field just to test it.** Compare a field off a record directly — \`if (x?.Field != null) { … }\`, \`if (x?.Field == null) { fail("…") }\` — and that narrows that field, and the record it came off, for what follows. \`?.\` reads through a record that may be absent; on one that is present, \`x.Field\` tests the same.
- **Using \`fail(…)\` for an ordinary skip.** A plain \`if\` with no \`else\` already does nothing; keep \`fail(…)\` for failures worth surfacing.`,
  engineClaims: [
    {
      construct: 'a field compared with a written text narrows a value that is one of several records',
      status: 'runs',
      probe: `
type HoldKind = <"Hold">
type MoveKind = <"Move">

node Hold {
  Kind: <HoldKind>
  Rule: <text>
}

node Move {
  Kind: <MoveKind>
  From: <text>
}

function \`Describe\`(r: <Hold | Move>) {
  if (r.Kind == "Hold") {
    return "held by \${r.Rule}"
  } else {
    return "moved from \${r.From}"
  }
}
`,
    },
    {
      construct: 'is type tests (union narrowing through a branch)',
      status: 'runs',
      probe: `
crm = connect \`@lf/attio\` using acme

function \`Route\`(ev: <crm-[:CompanyChange]->>) {
  if (ev is <crm-[x:CompanyChange WHERE x.Kind == "created"]->>) {
    ev-[rec:Company]-> {
      write rec { Description: "logged on creation" }
    }
  }
}
`,
    },
    {
      construct: 'is against a declared node (structural conformance as a test)',
      status: 'runs',
      probe: `
crm  = connect \`@lf/attio\` using acme
chat = connect \`@lf/slack\` using team_workspace

node Postable {
  Name: <text>
}

function \`Announce\`(evt: <crm-[:CompanyChange]->>) {
  channel = only(chat-[ch:Channels WHERE ch.Name == "alerts"]->)
  if (channel == null) { fail("channel not found") }

  evt-[co:Company]-> {
    if (co is <Postable>) {
      write channel-[:Messages]-> { Message: "\${co.Name}" }
    }
  }
}
`,
    },
    {
      construct: 'standalone fail() statement (a guard that fails the run)',
      status: 'runs',
      probe: `
inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme

function \`Intake\`(m: <inbox-[:Emails]->>) {
  if (m.From == "") {
    fail("no sender — refusing to create a contact without one")
  }
  write crm-[:People]-> { unique by (\`Email\`), Name: m.From, Email: m.From }
}
`,
    },
    {
      construct: "'else if' chains",
      status: 'runs',
      probe: `
inbox = connect \`@lf/resend\` using mail
crm   = connect \`@lf/attio\` using acme

function \`Intake\`(m: <inbox-[:Emails]->>) {
  sender = write crm-[:People]-> {
    unique by (\`Email\`)
    Name:  m.From
    Email: m.From
  }
  if (Text.includes(m.Subject, "order")) {
    write sender-[:Notes]-> { Title: "Order", Content: m.Subject }
  } else if (Text.includes(m.Subject, "invoice")) {
    write sender-[:Notes]-> { Title: "Invoice", Content: m.Subject }
  } else {
    write sender-[:Notes]-> { Title: "Other", Content: m.Subject }
  }
}
`,
    },
    {
      construct:
        'guard clause on an only-bound record (`if (x == null) { fail(…) }`) narrowing the write below it, plus a `? :` over an optional field',
      status: 'runs',
      probe: `
crm  = connect \`@lf/attio\` using acme
chat = connect \`@lf/slack\` using team_workspace

function \`Notify Company Change\`(evt: <crm-[:CompanyChange]->>) {
  channel = only(chat-[ch:Channels WHERE ch.Name == "automation-alerts"]->)
  if (channel == null) { fail("channel not found") }

  if (evt is <crm-[x:CompanyChange WHERE x.Kind == "created"]->>) {
    evt-[co:Company]-> {
      domain      = first(co.Domains)
      \`Domain Line\` = domain != null ? "\\n<https://\${domain}|\${domain}>" : ""

      write channel-[:Messages]-> {
          Message: "*New company in Attio:* \${co.Name}\\n\${co.Description}\${\`Domain Line\`}"
      }
    }
  }
}

listen to crm-[:Companies]->-[c:Changes WHERE c.Kind IN ["created", "updated"]]-> fire \`Notify Company Change\`
`,
    },
    {
      construct: 'a chain of flat guard clauses, each narrowing a separate only-bound binding',
      status: 'runs',
      probe: `
crm  = connect \`@lf/attio\` using acme
chat = connect \`@lf/slack\` using team_workspace

function m(evt: <crm-[:CompanyChange]->>) {
  channel = only(chat-[ch:Channels WHERE ch.Name == "alerts"]->)
  if (channel == null) { fail("channel not found") }

  evt-[co:Company]-> {
    owner = only(co-[t:Team]->)
    if (owner == null) { fail("no owner") }

    write channel-[:Messages]-> { Message: "\${co.Name} owned by \${owner.Name}" }
  }
}
`,
    },
  ],
};
