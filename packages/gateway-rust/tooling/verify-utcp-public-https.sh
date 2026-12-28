#!/usr/bin/env bash
# Run the warm gateway against a TLS fixture with no external network.
set -euo pipefail

cd -- "$(dirname -- "$0")/../../.."
python3 scripts/artifact-retention.py --run utcp-public-https -- bash -s <<'FIXTURE'
set -euo pipefail

binary=.jait/artifacts/gateway-rust-target/debug/jait-gateway
work=$JAIT_DISPOSABLE_DIR
project=$work/project
artifacts=$project/.jait/artifacts
tls=$work/tls
uid=$(id -u)
gid=$(id -g)

mkdir -p "$work/lib" "$tls" "$artifacts/disposable" "$artifacts/gateway-rust-target/debug"
mkdir -p "$project/packages/gateway-rust/"{tooling,tests/fixtures}
cp --reflink=auto -- "$binary" "$work/jait-gateway"
sha256sum "$work/jait-gateway"
cp packages/gateway-rust/tooling/utcp-mcp.test.mjs "$project/packages/gateway-rust/tooling/"
cp packages/gateway-rust/tests/fixtures/utcp-*.json "$project/packages/gateway-rust/tests/fixtures/"

# The locally cached Alpine image runs Node. Bundle the warm binary's own
# loader and libraries so the original glibc executable can run beside it.
ldd "$binary" > "$work/ldd.txt"
loader=$(awk '$1 ~ /^\// {print $1; exit}' "$work/ldd.txt")
test -n "$loader"
while IFS= read -r library; do
  cp -L -- "$library" "$work/lib/"
done < <(awk '$2 == "=>" && $3 ~ /^\// {print $3} $1 ~ /^\// {print $1}' "$work/ldd.txt")
launcher=$artifacts/gateway-rust-target/debug/jait-gateway
printf '#!/bin/sh\nexec /fixture/lib/%s --library-path /fixture/lib /fixture/jait-gateway "$@"\n' \
  "$(basename -- "$loader")" > "$launcher"
chmod +x "$launcher"

# Only the disposable gateway process trusts this fixture CA.
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj '/CN=Jait UTCP fixture CA' \
  -addext 'basicConstraints=critical,CA:TRUE' -addext 'keyUsage=critical,keyCertSign,cRLSign' \
  -keyout "$tls/ca-key.pem" -out "$tls/ca.pem" > "$tls/setup.log" 2>&1
openssl req -new -newkey rsa:2048 -nodes -subj '/CN=utcp-fixture.test' \
  -keyout "$tls/server-key.pem" -out "$tls/request.pem" >> "$tls/setup.log" 2>&1
printf 'subjectAltName=DNS:utcp-fixture.test\nextendedKeyUsage=serverAuth\n' > "$tls/extensions"
openssl x509 -req -days 1 -in "$tls/request.pem" -CA "$tls/ca.pem" -CAkey "$tls/ca-key.pem" \
  -CAcreateserial -extfile "$tls/extensions" -out "$tls/server.pem" >> "$tls/setup.log" 2>&1

# Only interface setup uses a capability. Node and the gateway run as the
# invoking user, and all host mounts are read-only.
docker --host unix:///var/run/docker.sock run --rm --init --pull=never --network none \
  --read-only --cap-drop=ALL --cap-add=NET_ADMIN --cap-add=SETUID --cap-add=SETGID \
  --security-opt no-new-privileges --pids-limit=384 --memory=2g --cpus=2 \
  --add-host utcp-fixture.test:11.0.0.42 --env FIXTURE_UID="$uid" --env FIXTURE_GID="$gid" \
  --mount "type=bind,source=$work,destination=/fixture,readonly" \
  --tmpfs "/fixture/project/.jait/artifacts/disposable:uid=$uid,gid=$gid,mode=0700,noexec,nosuid,nodev,size=128m" \
  --env JAIT_UTCP_TEST_HTTPS_DIR=/fixture/tls \
  --entrypoint /bin/sh node:24-alpine -ec '
    ip addr add 11.0.0.42/32 dev lo
    test -z "$(ip route show default)"
    exec node -e "
      process.setgroups([]);
      process.setgid(Number(process.env.FIXTURE_GID));
      process.setuid(Number(process.env.FIXTURE_UID));
      const {status} = require(\"node:child_process\").spawnSync(process.execPath, [
        \"--test\", \"--test-reporter=tap\", \"/fixture/project/packages/gateway-rust/tooling/utcp-mcp.test.mjs\",
      ], {stdio: \"inherit\"});
      process.exitCode = status ?? 1;
    "
  '
FIXTURE
