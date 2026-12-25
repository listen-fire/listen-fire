---
"@listen-fire/movement-lang": patch
---
A written type's members may break across lines wherever TypeScript's union may, whatever the members are: quoted text, a type's name, a walk or `null`. 0.18.1 refused a break right after `<` or right before `>`, any break in a list of names, a walk or `number | null`, and a break between `|` and `null`; 0.16 accepted them. Inside the brackets the parser skips whitespace, line breaks and `#` comment lines by one rule. A leading `|` before the first member parses, and a record type's field may start on the line after its `:`. No program that parses today stops parsing.
