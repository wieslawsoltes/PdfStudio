#!/usr/bin/env bash
# Recreates PUBLIC TEST IDENTITIES. Never use these keys outside tests.
# OpenSSL 3; certificate validity is pinned to 2025-2040 for deterministic tests.
set -euo pipefail
fixture_dir="$(cd -- "$(dirname -- "$0")" && pwd)/fixtures"
mkdir -p "$fixture_dir"
fixture_tmp="$(mktemp -d)"
trap 'rm -rf "$fixture_tmp"' EXIT
cd "$fixture_tmp"
mkdir newcerts
: > index.txt
printf '1000\n' > serial
printf '1000\n' > crlnumber
cat > ca.cnf <<'CONFIG'
[ ca ]
default_ca = CA_default
[ CA_default ]
dir = .
database = $dir/index.txt
new_certs_dir = $dir/newcerts
certificate = $dir/root.pem
private_key = $dir/root-key.pem
serial = $dir/serial
crlnumber = $dir/crlnumber
default_md = sha256
default_days = 3650
default_crl_days = 30
policy = policy
unique_subject = no
[ policy ]
commonName = supplied
[ root ]
basicConstraints = critical,CA:true,pathlen:2
keyUsage = critical,keyCertSign,cRLSign
subjectKeyIdentifier = hash
authorityKeyIdentifier = keyid:always
[ document ]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature,nonRepudiation
subjectKeyIdentifier = hash
authorityKeyIdentifier = keyid,issuer
[ timestamp ]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,timeStamping
subjectKeyIdentifier = hash
authorityKeyIdentifier = keyid,issuer
[ ocsp ]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = OCSPSigning
noCheck = ignored
subjectKeyIdentifier = hash
authorityKeyIdentifier = keyid,issuer
CONFIG
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out root-key.pem 2>/dev/null
openssl req -new -key root-key.pem -subj '/CN=PdfStudio TEST Root' -out root.csr
# Bootstrap a CA certificate; then replace it with a pinned self-signed revision.
openssl req -x509 -new -key root-key.pem -subj '/CN=PdfStudio TEST Root' -days 7300 -out root.pem
openssl ca -batch -selfsign -config ca.cnf -keyfile root-key.pem -in root.csr -out root-pinned.pem -extensions root -startdate 20250101000000Z -enddate 20400101000000Z -notext >/dev/null 2>&1
mv root-pinned.pem root.pem
for kind in rsa ec256 ec384 tsa ocsp; do
  if [[ "$kind" == ec256 ]]; then openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$kind-key.pem" 2>/dev/null
  elif [[ "$kind" == ec384 ]]; then openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-384 -out "$kind-key.pem" 2>/dev/null
  else openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$kind-key.pem" 2>/dev/null; fi
  openssl req -new -key "$kind-key.pem" -subj "/CN=PdfStudio TEST $kind signer" -out "$kind.csr"
  extension=document
  if [[ "$kind" == tsa ]]; then extension=timestamp; fi
  if [[ "$kind" == ocsp ]]; then extension=ocsp; fi
  openssl ca -batch -config ca.cnf -in "$kind.csr" -out "$kind.pem" -extensions "$extension" -startdate 20250101000000Z -enddate 20350101000000Z -notext >/dev/null 2>&1
  openssl x509 -in "$kind.pem" -outform DER -out "$kind.der"
  cp "$kind.pem" "$kind.der" "$kind-key.pem" "$fixture_dir/"
done
openssl x509 -in root.pem -outform DER -out root.der
openssl pkcs12 -export -inkey rsa-key.pem -in rsa.pem -certfile root.pem -passout pass:fixture-password -name 'PdfStudio TEST identity' -out identity.p12
openssl pkcs8 -topk8 -in rsa-key.pem -v2 aes-256-cbc -iter 2048 -passout pass:fixture-password -out encrypted-key.pem
# A current full CRL, then a revoked CRL for a different fixture.
openssl ca -gencrl -config ca.cnf -crl_lastupdate 20261129000000Z -crl_nextupdate 20261229000000Z -out good-crl.pem >/dev/null 2>&1
openssl crl -in good-crl.pem -outform DER -out good-crl.der
openssl ca -config ca.cnf -revoke ec256.pem -crl_reason keyCompromise >/dev/null 2>&1
openssl ca -gencrl -config ca.cnf -crl_lastupdate 20261129000000Z -crl_nextupdate 20261229000000Z -out revoked-crl.pem >/dev/null 2>&1
openssl crl -in revoked-crl.pem -outform DER -out revoked-crl.der
printf 'PdfStudio independent CMS interoperability fixture\n' > content.bin
openssl cms -sign -binary -in content.bin -signer rsa.pem -inkey rsa-key.pem -certfile root.pem -md sha256 -outform DER -out openssl-cms.der
openssl cms -sign -binary -in content.bin -signer rsa.pem -inkey rsa-key.pem -certfile root.pem -md sha256 -keyopt rsa_padding_mode:pss -outform DER -out openssl-pss.der
# Fresh OCSP timestamps are verified at their signed producedAt in the tests.
openssl ocsp -index index.txt -rsigner ocsp.pem -rkey ocsp-key.pem -CA root.pem -issuer root.pem -cert rsa.pem -respout good-ocsp.der -ndays 30 >/dev/null 2>&1
openssl ocsp -index index.txt -rsigner root.pem -rkey root-key.pem -CA root.pem -issuer root.pem -cert ec256.pem -respout revoked-ocsp.der -ndays 30 >/dev/null 2>&1
cat > tsa.cnf <<'CONFIG'
[ tsa ]
default_tsa = tsa_config
[ tsa_config ]
dir = .
serial = $dir/tsa-serial
crypto_device = builtin
signer_cert = $dir/tsa.pem
certs = $dir/root.pem
signer_key = $dir/tsa-key.pem
signer_digest = sha256
default_policy = 1.2.3.4.1
other_policies = 1.2.3.4.2
digests = sha256, sha384, sha512
accuracy = secs:1, millisecs:500
clock_precision_digits = 3
ordering = yes
tsa_name = yes
ess_cert_id_chain = yes
ess_cert_id_alg = sha256
CONFIG
printf '01\n' > tsa-serial
openssl ts -query -data content.bin -sha256 -cert -out timestamp-request.der 2>/dev/null
openssl ts -reply -config tsa.cnf -queryfile timestamp-request.der -out timestamp-response.der 2>/dev/null
openssl ts -reply -in timestamp-response.der -token_out -out timestamp-token.der 2>/dev/null
cp root.pem root.der identity.p12 encrypted-key.pem good-crl.der revoked-crl.der content.bin openssl-cms.der openssl-pss.der good-ocsp.der revoked-ocsp.der timestamp-request.der timestamp-response.der timestamp-token.der "$fixture_dir/"
# Kept solely to generate independent nonce-bound TSA responses during tests.
cp tsa.cnf "$fixture_dir/tsa.cnf"
printf 'Public test fixtures generated in %s\n' "$fixture_dir"
