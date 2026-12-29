#!/bin/bash
# Supplied only by the managed gateway after the container has been inspected.
set -euo pipefail
origin_socket=/run/jait-preview-origin.sock
control_dir=/tmp/jait-preview-control
interfaces=(/sys/class/net/*)
if (( EUID == 0 )) || [[ ${interfaces[*]} != /sys/class/net/lo || ! -S $origin_socket ||
                        ${1:-} != public-socks || ${2:-} != 1080 ]]; then
  echo 'Obscura requires the private managed public relay' >&2
  exit 1
fi
umask 077
mkdir "$control_dir"
export HOME="$control_dir" PYTHONDONTWRITEBYTECODE=1
# Only the adapter may use the private control pipe. The server receives a new
# per-container bearer token via its environment, never the command line.
exec 5<&0 6>&1 0</dev/null 1>&2
cleanup() {
  jobs -pr | xargs -r kill 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 143' TERM
trap 'exit 130' INT
socat TCP4-LISTEN:1080,bind=127.0.0.1,reuseaddr,fork "UNIX-CONNECT:$origin_socket" 5<&- 6>&- &
OBSCURA_CDP_TOKEN=$(python3 -I -B -c 'import secrets; print(secrets.token_hex(32))' 5<&- 6>&-)
export OBSCURA_CDP_TOKEN
# socks5h delegates DNS to the gateway. The container has no external route.
obscura serve --host 127.0.0.1 --port 9222 --max-connections 1 \
  --workers 1 --proxy socks5h://127.0.0.1:1080 --font-dir /usr/share/fonts/truetype \
  5<&- 6>&- &
python3 -B /opt/jait/bridge.py 0<&5 1>&6 5<&- 6>&- &
exec 5<&- 6>&-
wait -n
