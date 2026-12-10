---
"@listen-fire/module-kit": patch
---

A module's bundle no longer carries the path of the folder the build was started from, so the folders of the machine that built it no longer end up inside the published component. Two builds of a whole component are still not the same file.
