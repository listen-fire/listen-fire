---
"@listen-fire/dropbox": minor
---

A read of a folder used to be Dropbox's first page of entries only, with no word that there were more, so a big folder came back short and a write that looked for a folder of the same name in it could miss it and make another. It now follows `has_more` and the cursor to the end (`list_folder/continue`, 2000 entries a page) and fails naming the folder, the pages read and the new setting `folder_pages` (default 50 pages, 100,000 entries) when the folder is longer. A cursor Dropbox gives twice fails the read too. Give the setting at connect with `--setting`.

### Breaking

- A program that read a folder of more than one page and took what came back now gets every entry, or a failure. A write along `Folders` whose parent has more entries than `folder_pages` allows fails; raise the setting.
