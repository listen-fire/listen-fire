---
"@listen-fire/engine": patch
---
The engine declares the least `@listen-fire/module-kit` it runs beside: `>=0.18.1 <1.0.0`, an optional peer (a host with no module kit is not asked for one). A kit before 0.18.1 never reads the step call's budget, so a capped run beside it passed its cap with no sign. The module's wire carries neither the kit's version nor an acknowledgement of the budget, so the engine cannot refuse such a module at run time; the range is the check.
