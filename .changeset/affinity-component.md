---
"@listen-fire/affinity": minor
---

Affinity now ships as a WebAssembly component that declares `files`, and matches a company or a person by `unique by`, with a near name match through the host's judge.

A write finds the record it changes with Affinity's exact rules first, and a record they find is adopted with no judge. `unique by (Name)` or `unique by (Domain)` names a company, and `unique by (Email)` or `unique by (`First name`, `Last name`)` names a person; a field Affinity cannot search fails the run by name, before a request is sent. `unique by (FUZZY Name)` on a company, and `FUZZY` before a person's first or last name, sends near names to the host's judge when no rule finds a record: Affinity is searched for names that contain the written one, your own records first, and at most 10 go to the judge. The setting `judge_candidates` changes the 10 (any whole number of at least 1, no upper limit). The judge is sent each candidate's `Name`, `Domain`, `Domains` and `Global` for a company, and `First name`, `Last name`, `Full name`, `Email` and `Emails` for a person, and the record the write carries. A company only on Affinity's global list is found by its domain, and otherwise only when the judge picks it. A `www.` difference is the same domain. With more than one record fitting, a record of yours is preferred over a global one, then a person who holds the email as their primary email over one who holds it as another email; two records still left refuse the write, and the text names up to five of them. A search reads every record Affinity holds for the name, domain or email, 500 at a time, and only a record that fits the rule counts. A name is compared with case, outer spaces and doubled spaces ignored, and a person's first name and last name each on its own, so a person with a first name alone is found again.

A file goes to Affinity as one multipart part that states its length, read from listen-fire's store as a stream. A request that fails is sent again by the module kit's rule.

### Breaking

- A `match` on an Affinity company or person with no `unique by` now fails `listen-fire check` (`MOV_MATCH_NO_IDENTITY`). Add `unique by (…)` naming a field above. A write with no `unique by` still uses Affinity's own rules.
- A company found by its name that holds other domains and not the written one is no longer adopted: `{ Name: "Apollo", Domain: "apollo.com" }` does not find the `Apollo` that holds `apollo.io`. With `FUZZY Name` it goes to the judge with the near names; without it the write creates a new company. Before, the name adopted it and the written domain was dropped.
- Two records that match equally now refuse the write. Before, the first record in Affinity's order was adopted. Two companies holding one domain, and two people holding one email, are refused; merge them in Affinity.
- A write whose search for the existing record fails now fails. Before, a failed search read as "no candidates" and the write created a record.
- A company whose domain Affinity refuses now fails the write as not applied. Before, it was written without the domain.
- A note Affinity refuses for its content (400, 422, or a parent merged away) now fails the write as not applied, with Affinity's message. Before, the write succeeded with an empty id.
- A custom field that points at people or companies is write only: a program that reads one fails at `listen-fire check`. Before, the catalog offered it for reading and the run failed.
- A write answered with a server error, or whose answer was lost, is not sent again: it fails as one that may have been applied. A 429 with no `Retry-After` quiets the credential for the kit's default, not 30 seconds. A read of related records fails on a server error where it left the record out. In a host that loads the module in its own process, Affinity's own limit on requests per run is gone; listen-fire counts the requests of a served module and of a component.
- A refused API key (Affinity answers 401) is remembered for 10 seconds for that key and address. A run in those 10 seconds fails at once with `Affinity refused the API key: reconnect the @lf/affinity credential.` and sends no request; connecting again with the same key waits out the 10 seconds.
- A file with no length, such as one made from a web address, is refused before anything is sent, as not applied. An unreadable stored file fails the write. Before, the inline text was sent or the upload was skipped.
- A search for an existing record that has read the setting `search_records` (5000, any whole number of at least 1) with more to come refuses the write by name, as not applied: name a narrower `unique by`, or raise the setting. Before, a search read at most 500 records: a search by name then decided on those, and a search by domain or email refused.
- A value Affinity cannot take fails the write by name, as not applied, before anything is sent: an option a ranked dropdown does not have, text that is not a number or a date, a list's field written on the company rather than its entry. Before, the value was dropped and the write succeeded. A field written as `null` or `""` is cleared, where before it was left as it was.
- A note with empty `Content`, and a write along `Files` with no `File`, fail as not applied. Before, each succeeded with an empty id and wrote nothing.
- A write that fails after one of its requests was done fails as one that may have been applied, and its text lists what Affinity had done. Before, a refusal of a later request read as not applied.
- A page token Affinity gives twice in one read fails the read by name. Before, the read went on until the call's deadline.
- A person or company field that names nobody fails the write. Before, the field was skipped.
- A failure before any request that changes data reads as not applied, whatever its kind. Before, a plain error carried no outcome.
- A number field takes numeric text and refuses a truth value. Before, `true` was sent as 1.
- A record or a list written to a text field, or to a field that names a person or a company, fails the write by name, as not applied. Before, it was written, or searched for and created, as `[object Object]`.
- A search that finds a record can make at most 30 requests (10 for each of three searches) at the default `search_records`, and a write that finds nothing and creates searches again, so at most 50 (40 without `FUZZY`); lower the setting to lower it.
- An update whose later request answers 404 fails. Before, it read as the record being gone, and the engine created a new one.
- A read answered with a server error whose body says 404 is a failure. Before, a read of a company, a person or a change's record took it for the record being gone.
- A program that embeds the module builds its client with a fetch: `getAffinityClient(key, baseUrl, { fetch })`, and `AffinityHost` carries `files` where it carried `fetch`.
