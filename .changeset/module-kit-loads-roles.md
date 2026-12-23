---
"@listen-fire/module-kit": patch
---
`loadRoleBytes` (`@listen-fire/module-kit/component_role_host`) loads a WebAssembly module that fills the models, judge, files or ocr role as a client of its slot: `call(method, params)` answers the result or throws `SlotRefused`, and `handle(text)` answers a raw envelope. Each call is handed its id and base URL in its envelope, as an adapter's is. A call's time limit is its role's (`ROLE_CALL_DEADLINE_MS`: models and ocr 600 s, judge 610 s, files 120 s), and `callDeadlineMs` overrides it. A role component that imports `host-models` or declares a capability is refused by name.
