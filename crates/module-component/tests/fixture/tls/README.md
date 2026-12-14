# A certificate authority and a server certificate for the lent connection's tests

Made for `tests/role.rs` alone and used nowhere else: the tests' TLS listener
presents `server.pem` (for `localhost`, `127.0.0.1` and `::1`), and the
module's TLS sessions trust `ca.pem` and nothing more. The authority's key was
thrown away once it signed the server's certificate. Both are valid for 100
years.

Made with OpenSSL 3, from this folder (`ca.key` is written outside it and
deleted after):

```
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout "$TMPDIR/ca.key" -out ca.pem -days 36500 -subj "/CN=listen-fire module-component test CA"
openssl req -x509 -CA ca.pem -CAkey "$TMPDIR/ca.key" -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout server.key -out server.pem -days 36500 -subj "/CN=localhost" -addext "subjectAltName=DNS:localhost,IP:127.0.0.1,IP:::1" -addext "basicConstraints=critical,CA:FALSE" -addext "extendedKeyUsage=serverAuth"
```
