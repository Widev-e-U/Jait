#!/usr/bin/env bash
# Stable daily-timer entrypoint. No deletion until complete discovery succeeds.
set -euo pipefail
repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
exec python3 "$repo/scripts/artifact-retention.py" --root "${JAIT_ARTIFACTS:-$repo/.jait/artifacts}" --days "${MIN_AGE_DAYS:-7}" --apply "$@"
