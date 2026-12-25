---
"@listen-fire/movement-lang": patch
---
Narrow break: a written type is checked by one sequence wherever it is written. A typed variable, a list of records and a closure type's parameters and return naming the adapter where the connection's name belongs are refused with `MOV_ADAPTER_NOT_CONSTRUCTED`; 0.18.1 checked them clean. A `type` whose target borrows a field's type is read as a typed variable's borrowed type is, so one borrowing through a collection (`type V = <chat-[:Channels]->.Name>`) is refused with `MOV_BORROW_UNKNOWN_ROOT`.
