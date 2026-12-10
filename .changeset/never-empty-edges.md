---
'@listen-fire/github': patch
'@listen-fire/evertrace': patch
'@listen-fire/gmail': patch
'@listen-fire/stripe': patch
---

An edge that always holds one record says so (`neverEmpty: true` beside `cardinality: 'one'`): GitHub's repository of a notification, pull request or issue, Evertrace's signal and list of a list entry, Gmail's message of a labeling and Stripe's subject of a change event. A program reads each with the plain `.Field`, and `listen-fire` 0.17 fails the run if the module ever answers none.
