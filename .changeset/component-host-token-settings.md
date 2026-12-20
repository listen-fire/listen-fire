---
"@listen-fire/module-kit": minor
---

`loadComponentModule` and `loadComponentBytes` take `tokenSettings`, the numbers a `jwtBearer` declaration is held to when a component's manifest is read (how many answer fields it may keep, how far `iat` is set back). They were always the defaults, so a program that set its own in `createEmbeddedHost` was checked at load by other numbers than the ones that make the token.
