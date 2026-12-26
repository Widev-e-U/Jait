#!/usr/bin/env bash
set -euo pipefail

# Verified Bun-free local deployment for the Rust gateway.
# Uses only Node, Cargo, and systemd (never invokes Bun).
project_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
script="$project_root/scripts/local-deploy-rust.mjs"

is_plan_only=0
for arg in "$@"; do
  if [[ "$arg" == "--plan" ]]; then
    is_plan_only=1
  fi
done

if [[ "$is_plan_only" -eq 1 ]]; then
  exec node "$script" "$@"
fi

exec systemd-run --user --scope \
  --property=MemoryHigh=10G \
  --property=MemoryMax=12G \
  --property=RuntimeMaxSec=7200 \
  node "$script" "$@"
