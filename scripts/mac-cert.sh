#!/bin/sh
# Makes the free certificate that signs the Mac app: mac-cert.sh <new file.p12>
# Not trusted by Apple, but always the same signature: macOS keeps the permission after an update.
set -e
case "$1" in /* | ?:*) ;; *) echo "a full path, please" >&2; exit 1 ;; esac
tmp=$(mktemp -d)
cd "$tmp"
cat > config <<END
[req]
prompt = no
distinguished_name = name
x509_extensions = use
[name]
CN = Phrase X
[use]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
END
openssl req -x509 -newkey rsa:2048 -nodes -days 7300 -config config -keyout key.pem -out cert.pem 2> /dev/null
# old algorithms: the only ones macOS imports. The password is no secret (macOS wants one): the file is
openssl pkcs12 -export -inkey key.pem -in cert.pem -name "Phrase X" -passout pass:phrasex \
  -certpbe PBE-SHA1-3DES -keypbe PBE-SHA1-3DES -macalg sha1 -out cert.p12
mv cert.p12 "$1"
cd /
rm -r "$tmp"
