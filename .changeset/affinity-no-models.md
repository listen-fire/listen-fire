---
"@listen-fire/affinity": minor
---

Breaking, released with listen-fire 0.18: the module asks no model. A company is still found by its domain or its exact name in the workspace, and a person by an email or their exact first and last name. Otherwise the records the search found go to the engine's judge, which picks one or none; with no judge installed, a new record is created. A name is searched as written. A person is written by `First name` and `Last name`; `Full name` is read only. A location field takes a record of `street_address`, `city`, `state`, `country` and `continent`, and text is refused. The module no longer takes `ctx.models` and no longer depends on `@listen-fire/anthropic`.
