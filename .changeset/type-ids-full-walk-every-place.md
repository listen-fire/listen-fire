---
"@listen-fire/movement-lang": patch
---
Narrow break: a written type is checked by one sequence wherever it is written. A typed variable, a list of records, a closure type's parameters and return, a type test (`d is <chat_module-[:Channels]->>`) and a node literal's edge naming the adapter where the connection's name belongs are refused with `MOV_ADAPTER_NOT_CONSTRUCTED`; 0.18.1 checked them clean. A `type` whose target borrows a field's type is read as a typed variable's borrowed type is; one borrowing through a collection (`type V = <chat-[:Channels]->.Name>`) still checks clean, the collection's name standing for the record it holds.
