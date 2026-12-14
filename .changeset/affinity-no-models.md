---
"@listen-fire/affinity": minor
---

Breaking, released with listen-fire 0.18: the module asks no model. It finds a company by its domain, then by its exact name in the workspace, and a person by an email they hold, then by their exact first and last name. Anything else creates a new record, so a near name such as "Acme Ltd" next to "Acme Limited" makes a second company. A name is searched as written. A person is written by `First name` and `Last name`; a write that names `Full name` is refused, and a match by it works. A location field takes a record of `street_address`, `city`, `state`, `country` and `continent`, and text is refused before anything is written. The module no longer takes `ctx.models` and no longer depends on `@listen-fire/anthropic`.
