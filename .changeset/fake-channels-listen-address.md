---
"@listen-fire/fake-channels": patch
---

The fake listens on `127.0.0.1` only, as it already did, and now takes `FAKE_CHANNELS_HOST` to name another address, for a setup that reaches it from another container. The line it prints shows the address in use.
