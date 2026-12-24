---
"@listen-fire/movement-lang": patch
---
A catalog whose field holds a record of a type it does not describe is refused where it is loaded, naming the field, its type and the type it holds ("type Deal: its field Value holds a record of type money, which the catalog does not describe: describe the type"); likewise a record of a union that is not described or has a member that is not. Before, such a catalog loaded and a value written to the field checked clean whatever it was (`write deal { Value: 7 }`). A narrow break for a host that builds its own catalog: describe the type.
