#!/usr/bin/env bash
set -euo pipefail
project_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"

target=""
plan_file=""
is_plan_only=0
forward_args=()

while (($# > 0)); do
  case "$1" in
    --rust)
      if [[ "$target" == "ts" ]]; then
        echo "[local-deploy] Choose either --rust or --ts" >&2
        exit 1
      fi
      target="rust"
      ;;
    --ts)
      if [[ "$target" == "rust" ]]; then
        echo "[local-deploy] Choose either --rust or --ts" >&2
        exit 1
      fi
      target="ts"
      ;;
    --plan)
      is_plan_only=1
      forward_args+=("$1")
      ;;
    --activate|--rollback|--restore)
      forward_args+=("$1")
      if (($# >= 2)); then
        shift
        plan_file="$1"
        forward_args+=("$1")
      fi
      ;;
    *)
      forward_args+=("$1")
      ;;
  esac
  shift
done

# Existing plan files dictate which controller owns --activate/--rollback/--restore.
if [[ -z "$target" && -n "$plan_file" && -f "$plan_file" ]]; then
  if node -e 'const p = JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8")); process.exit(p.runtimeTarget === "rust" ? 0 : 1);' "$plan_file" 2>/dev/null; then
    target="rust"
  else
    target="ts"
  fi
fi

# When neither --rust nor --ts is passed, follow the currently active gateway:
# running `bun run deploy:local` inside the Rust gateway runs the Rust local deploy.
if [[ -z "$target" ]]; then
  if node --input-type=module -e 'import { pathToFileURL } from "node:url"; const { detectLiveRustGateway } = await import(pathToFileURL(process.argv[1]).href); process.exit(detectLiveRustGateway() ? 0 : 1);' "$project_root/scripts/local-deploy-rust.mjs" 2>/dev/null; then
    target="rust"
  else
    target="ts"
  fi
fi

if [[ "$target" == "rust" ]]; then
  script="$project_root/scripts/local-deploy-rust.mjs"
  mem_high="10G"
  mem_max="12G"
else
  script="$project_root/scripts/local-deploy.mjs"
  mem_high="6G"
  mem_max="8G"
fi

if [[ "$is_plan_only" -eq 1 ]]; then
  exec node "$script" "${forward_args[@]}"
fi
exec systemd-run --user --scope --property="MemoryHigh=$mem_high" --property="MemoryMax=$mem_max" \
  --property=RuntimeMaxSec=7200 node "$script" "${forward_args[@]}"
