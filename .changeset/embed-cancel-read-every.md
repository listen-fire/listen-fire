---
"@listen-fire/embed": patch
---
`limits.cancelReadEverySeconds` sets how often, at most, a run's step reads its cancel from the store (default 3, as before). A cancel made in another process that shares the store is noticed up to that late.
