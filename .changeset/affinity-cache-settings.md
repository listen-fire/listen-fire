---
"@listen-fire/affinity": minor
---

Four more numbers of the Affinity module are settings, with today's number as the default: `schema_cache_seconds` (300, how long the workspace's fields and lists are kept), `refused_key_seconds` (10, how long a refused API key answers the calls after it), `held_shapes` (256 credentials' shapes held) and `page_size` (500 records a request, at most). A value outside its range fails by the setting's name. Give them at connect with `--setting`.
