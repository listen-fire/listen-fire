---
"@listen-fire/google-drive": minor
"@listen-fire/fake-channels": patch
---

A program reads a spreadsheet's cells by their addresses, written in the walk's `WHERE`, and gets exactly those cells back:

```
sheet = only(drive-[s:Spreadsheet WHERE s.Title == "Pipeline Sheet"]->)
rates = sheet-[c:Cells WHERE c.Cell IN ["Dashboard!B2", "Dashboard!C3"]]->
```

- One cell is `c.Cell == "Dashboard!B2"`. Several are `IN` a list, `List.includes([…], c.Cell)` or an `OR` of `==`. Before this release a cell read answered no cells, whatever its `WHERE` said.
- The same program checks with no spreadsheet chosen in the connection, and with one chosen. Before, `listen-fire check` refused a cell read with no spreadsheet chosen: "nothing describes Cell".
- A walk whose `WHERE` names no address fails the run with: "Google Sheets reads the Cells of a spreadsheet only by their addresses, and this walk's WHERE names none it can read. Name them in the WHERE as `c.Cell == "Sheet1!B2"`, `c.Cell IN ["Sheet1!B2", "Sheet1!C3"]`, or an OR of those. Any other test of Cell names no address."
- The module's texts spell a `WHERE` as the language does (`s.Title == "Pipeline Sheet"`).

The fake Sheets in `@listen-fire/fake-channels` answers a read of one cell with what a cell write stored there, else with the header or table row the cell sits in.

### Breaking

- A connection set to one spreadsheet (`{ spreadsheet: "Pipeline Sheet" }`) names its cell edges `Cells` and `Named Cells`, as a spreadsheet does everywhere else. It named them `Cell` and `Named cell` before, and neither could be read. A program that writes along `Cell` or `Named cell` from such a connection is refused by `listen-fire check`: write along `Cells` or `Named Cells`.
