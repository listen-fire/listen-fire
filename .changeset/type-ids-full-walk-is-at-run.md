---
"@listen-fire/movement-lang": patch
---
A type test written by a walk runs: `d is <at-[o:Bases WHERE o.Name == "Ops"]->-[:Deals]->>` is true of a row of the `Ops` base's `Deals` and, where each base's table has an id of its own, false of a row of the other base's `Deals` (the two sentences below say what a type test tells apart), where the run stopped saying a type test walks one hop off its system. The check hands the run the key each `IS` test's type resolved to (the `isKeys` stamp on the `if` condition), and the run compares the record's stamp with it through the one stamp rule. A last hop that picks a member is decided on the record: the run compares it with the type the hop's records carry and applies the WHERE to its own fields. An earlier hop's WHERE is accepted when it is only a selection: it picks a member, by every one of its parts. The check refuses, with `MOV_IS_WALK_WHERE_UNDECIDED`, an earlier hop's WHERE that is more than that, and a last hop's that reads an earlier hop:

- an earlier hop's WHERE that picks no member (`<at-[c:Companies WHERE c.Tier == "Gold" || c.Tier == "Silver"]->-[:Deals]->>`, which would hold of every Deal): test the type, and compare a field of the record beside it;
- an earlier hop's WHERE that picks its member by only some of its parts (`o.Name == "Ops" && o.Region == "EU"`, the Name deciding), or of several parts where the host names no deciding part: write only the parts that pick it;
- a last hop's WHERE that reads an earlier hop (`-[k:Deals WHERE k.Name == o.Name]->`): test the record's own fields there.

A type test tells types apart, not where a record came from: where a module gives two bases' `Deals` tables one id they are one type, and the test above holds of a `Deals` record of either base, so compare a field of the record beside the test to tell them apart. Where each table has an id of its own, the same test holds of the `Ops` base's records only.

A walk that lands on an edge of several types holds of a record of any of them, and is warned of as one hop is (`MOV_IS_UNION_MATCHES`). A program run with no keys from its check (a check before 0.18.2) runs a one hop test as before, and stops at a test of more than one hop, naming it and saying to check the program again.
