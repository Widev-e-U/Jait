#!/usr/bin/env bash
# Keep the managed Linux gateway and its server slot untouched.
set -euo pipefail
cd "$(dirname "$0")/../../.."
exec python3 scripts/artifact-retention.py --run matrix-binaries -- \
  python3 -B packages/gateway-rust/tooling/matrix_binaries.py "$@"
