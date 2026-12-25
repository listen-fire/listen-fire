---
"@listen-fire/movement-lang": patch
---
A written type's list of text choices may break across lines wherever TypeScript's union may: after `<`, before `>`, before a `|` or before `| null`, with a leading `|`, and with a `#` comment line between choices. 0.18.1 refused a break right after `<` or right before `>`; 0.16 accepted both. The parser reads the list in one place, so every place a type is written takes the same layouts. No program that parses today stops parsing.
