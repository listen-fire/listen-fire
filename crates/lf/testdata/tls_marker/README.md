# A certificate whose only name is a marker, for `pg_tls.rs`'s tests

`server.pem` lists one name, `marker-q7v2-chosen-by-the-server.invalid`, and is signed by `ca.pem`. The test connects to it as `localhost`, so the name does not match, and checks that the refusal does not repeat the name: the names a certificate lists are the server's to choose. The authority's key was thrown away once it signed the server's certificate. Both are valid for 100 years.

Made with OpenSSL 1.1.1, from this folder (`ca.key`, `server.csr` and `ext` are written outside it and deleted after):

```
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout "$TMPDIR/ca.key" -out ca.pem -days 36500 -subj "/CN=listen-fire pg_tls marker test CA"
openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout server.key -out "$TMPDIR/server.csr" -subj "/CN=marker-q7v2-chosen-by-the-server.invalid"
printf 'subjectAltName=DNS:marker-q7v2-chosen-by-the-server.invalid\nbasicConstraints=critical,CA:FALSE\nextendedKeyUsage=serverAuth\n' > "$TMPDIR/ext"
openssl x509 -req -in "$TMPDIR/server.csr" -CA ca.pem -CAkey "$TMPDIR/ca.key" -CAcreateserial -CAserial "$TMPDIR/ca.srl" -out server.pem -days 36500 -extfile "$TMPDIR/ext"
```
