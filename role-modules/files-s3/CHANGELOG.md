# @lf/files-s3

## 0.1.0

- The files role filled by an S3 compatible store: `files=@lf/s3`. It answers `files.put`, `files.owns`, `files.open` and `files.delete` on the key the host hands it, under the connection's bucket and optional `key_prefix`, and signs each request with AWS Signature Version 4 under the connection's own access key.
- Settings: `bucket`, `region`, `access_key_id` (secret), `secret_access_key` (secret), `key_prefix`, `path_style`, and the overrides `max_file_bytes` and `request_timeout_ms`. A store that is not AWS is given with the connection's `base_url_override`.
- Declares `reachesAnyHost`, because AWS's own address holds the bucket and region the operator chooses.
- It replaces the Node form `@listen-fire/s3-files`, which read its credentials from the machine when none were given; this module reads no AWS role and refuses a connection without both keys.
- A put the store may hold (sent with no answer, an answer that could not be read, or a status of 500 or more) is answered with the code `may_have_stored`, so the host keeps the file's row; the module never ends a call with a fault on purpose.
