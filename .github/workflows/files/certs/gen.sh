#!/bin/sh
# Generate the test CA and the server certificate for CI. The CA key is not kept.
set -e
cd "$(dirname "$0")"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-384 -sha384 -nodes -days 3650 \
    -keyout ca.key -out ca.crt \
    -subj "/O=Sylvia-IoT/CN=Sylvia-IoT Test CA" \
    -addext "basicConstraints=critical,CA:TRUE" \
    -addext "keyUsage=critical,keyCertSign,cRLSign"
openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-384 -nodes -keyout server.key -out server.csr \
    -subj "/O=Sylvia-IoT/CN=sylvia-iot"
cat > server.ext <<EXT
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature
extendedKeyUsage=serverAuth
subjectAltName=DNS:localhost,DNS:sylvia-iot,DNS:sylvia-iot.internal,DNS:*.sylvia-iot.internal,IP:127.0.0.1,IP:::1
EXT
openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial -sha384 -days 3650 \
    -extfile server.ext -out server.crt
chmod 644 server.key
rm -f ca.key ca.srl server.csr server.ext
