# Public cryptographic test fixtures

All private keys and passwords in this directory are deliberately public,
authored test data. They are not user credentials and must never be used for
production signing or installed as production trust anchors.

Run `../generate-fixtures.sh` from this directory, or run
`bash crates/pdf-studio-signing/tests/generate-fixtures.sh` from the repository.
The script uses OpenSSL and temporary CA state. It retains public certificates,
test leaf keys, CMS signatures, revocation evidence, and TSA configuration. The
root private key and temporary CA database are not retained.

`identity.p12` and `encrypted-key.pem` use `fixture-password`. Certificates have
fixed validity windows; CRLs use fixed November/December 2026 dates. OCSP and
timestamp fixtures contain their generation time, and tests use that time when
verifying freshness. Tests can generate additional nonce-bound timestamp replies
locally with `tsa-key.pem`; no network service is required.

Regeneration changes keys and signatures, so update the complete fixture set
together. Native tests independently verify generated CMS through OpenSSL. Wasm
tests exercise the same fixtures through the actual browser worker API.
