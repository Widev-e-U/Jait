#!/usr/bin/env bash
# Keep the managed Linux gateway and its server slot untouched.
set -euo pipefail
cd "$(dirname "$0")/../../.."
python3 scripts/artifact-retention.py --run matrix-binaries -- bash -s <<'FIXTURE'
set -euo pipefail
work=$JAIT_DISPOSABLE_DIR
manifest=$PWD/packages/gateway-rust
artifacts=$PWD/.jait/artifacts
target=$artifacts/gateway-rust-target/debug
RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 \
  node packages/gateway-rust/run.mjs test -p jait-gateway --no-run --message-format=json \
  --test binary_thread_routes --test binary_ws_messages --test binary_boot_services \
  --test binary_node_credentials --test binary_utcp_ownership --test binary_utcp_approval > "$work/build.jsonl" || { tail -c 1500 "$work/build.jsonl"; exit 1; }

# Only expose copies of executables and their loader dependencies.
mkdir "$work/bin"
cp --reflink=auto "$target/jait-gateway" "$work/bin/"
python3 - "$work" "$target" <<'PY'
import json, pathlib, shutil, sys
work, target = map(pathlib.Path, sys.argv[1:])
for line in (work/'build.jsonl').open():
    if not line.startswith('{'):
        continue
    row = json.loads(line)
    if row.get('reason') == 'compiler-artifact' and row['target']['kind'] == ['test']:
        path = pathlib.Path(row['executable']).resolve()
        assert path.is_relative_to(target)
        shutil.copy(path, work/'bin'/row['target']['name'])
PY
ldd "$work"/bin/* > "$work/libs"
mounts=()
while read -r lib; do
  cp -L "$lib" "$work/"
  mounts+=(--mount "type=bind,source=$work/$(basename "$lib"),destination=$lib,readonly")
done < <(awk '$2 == "=>" && $3 ~ /^\// {print $3} NF > 1 && $1 ~ /^\// {print $1}' "$work/libs" | sort -u)
uid=$(id -u)
gid=$(id -g)
while read -r suite name; do
  docker --host unix:///var/run/docker.sock run --rm --init --pull=never --network none \
    --read-only --cap-drop=ALL --security-opt no-new-privileges --user "$uid:$gid" \
    --memory=2g --cpus=2 --pids-limit=384 --workdir "$manifest" "${mounts[@]}" \
    --mount "type=bind,source=$work/bin,destination=$target,readonly" \
    --tmpfs "$artifacts/disposable:uid=$uid,gid=$gid,mode=0700,noexec,nosuid,nodev,size=128m" \
    --tmpfs "$artifacts/${suite//_/-}-tests:uid=$uid,gid=$gid,mode=0700,noexec,nosuid,nodev,size=128m" \
    --entrypoint "$target/$suite" node:24-alpine --exact "$name" | tee "$work/$suite.log"
  grep -Fxq "test $name ... ok" "$work/$suite.log"
  grep -Fq 'test result: ok. 1 passed; 0 failed; 0 ignored;' "$work/$suite.log"
done <<'CASES'
binary_utcp_approval utcp_listing_requires_canonical_saved_approval
binary_utcp_ownership utcp_rejects_repeated_owner_before_discovery
binary_thread_routes node_recovery::offline_node_history_import_resumes_shutdown_once
binary_ws_messages desktop_worker_sharing_refresh_preserves_terminal_denial
binary_node_credentials terminal_pairing_requires_browser_approval_and_revokes_both_credentials
binary_boot_services utcp::utcp_configured_connections_restore_reviewed_tools_for_the_saved_owner
CASES
FIXTURE
