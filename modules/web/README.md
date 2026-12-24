# @listen-fire/web

The web module's plugins fetch a page, find a person's profile, read what they are doing now, find a company's own site and research a subject.

## Limits

- A Notion link is read through a browser, and the page's HTML is turned into text by the `html-to-text` package (9.0.5). No other plugin of this module uses it.
- A very large or deeply nested Notion page can hold the module's processor for a long time while it is turned into text. The conversion runs in one step in the process that runs the module, so that process does its other work late or not at all until the conversion ends.
- `html-to-text` depends on `domutils`, which has two published advisories about processor time on very large or deeply nested documents: GHSA-42h4-gpjh-8xhf and GHSA-67qx-9g9r-35qr.
- The module applies no size bound or time limit to the HTML before it converts it, so there is no setting to lower.
- This repository's root `package.json` replaces `domutils` with a patched version, so a build here is patched. That replacement does not travel with the published package: installed from npm, the module gets the unpatched `domutils` that `html-to-text` 9 asks for.
- The fix is upstream's. No released `html-to-text` reaches a patched `domutils` yet, and the module moves to one when it does.
- Until then, a product that reads Notion links it does not control can leave those links out of what it passes to the module, or run the module in a process whose other work can wait.
