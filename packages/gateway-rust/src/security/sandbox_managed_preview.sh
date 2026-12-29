#!/bin/bash
# Runs inside the prepared browser image with --network=none, an interactive
# non-TTY stdin/stdout pair and a single read-only mount of the origin socket.
set -euo pipefail

origin_socket=/run/jait-preview-origin.sock
control_dir=/tmp/jait-preview-control
rfb_socket=$control_dir/rfb.sock
address=${1:-}
port=${2:-}
interfaces=(/sys/class/net/*)
if (( EUID == 0 )) || [[ ${interfaces[*]} != /sys/class/net/lo || ! -S $origin_socket ]]; then
  echo 'Managed preview requires a nonroot, isolated container and its origin socket' >&2
  exit 1
fi
if [[ ! $port =~ ^[1-9][0-9]{0,4}$ ]] || (( port > 65535 )); then
  echo 'Invalid managed preview origin port' >&2
  exit 1
fi

umask 077
mkdir "$control_dir"
mkdir -p /tmp/.X11-unix
export DISPLAY=:99 HOME="$control_dir"
# Reserve the attached streams for Chrome's NUL-delimited CDP protocol. Background
# commands need an explicit stdin redirect or Bash replaces stdin with /dev/null.
exec 5<&0 6>&1 0</dev/null 1>&2
cleanup() {
  jobs -pr | xargs -r kill 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 143' TERM
trap 'exit 130' INT

relay() {
  socat "$1-LISTEN:$port,bind=$2,reuseaddr,fork" "UNIX-CONNECT:$origin_socket" 5<&- 6>&- &
}
network_flags=(--no-proxy-server)
case "$address" in
  public-socks)
    # Chromium sends hostnames to the private SOCKS relay. Include loopback
    # targets in that policy and suppress speculative DNS outside the proxy.
    [[ $port == 1080 ]]
    relay TCP4 127.0.0.1
    network_flags=(
      "--proxy-server=socks5://127.0.0.1:$port"
      '--proxy-bypass-list=<-loopback>'
      '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'
      --disable-quic
    )
    ;;
  localhost)
    relay TCP4 127.0.0.1
    relay TCP6 '[::1]'
    ;;
  127.*)
    if [[ ! $address =~ ^127(\.[0-9]{1,3}){3}$ ]]; then
      echo 'Invalid managed preview IPv4 address' >&2
      exit 1
    fi
    relay TCP4 "$address"
    ;;
  ::1) relay TCP6 '[::1]' ;;
  *)
    echo 'Invalid managed preview origin address' >&2
    exit 1
    ;;
esac

Xvfb :99 -nolisten tcp -screen 0 1280x720x24 5<&- 6>&- &
x_pid=$!
for _ in {1..50}; do
  [[ -S /tmp/.X11-unix/X99 ]] && break
  kill -0 "$x_pid"
  sleep 0.1
done
[[ -S /tmp/.X11-unix/X99 ]]
openbox 5<&- 6>&- &
(
  while true; do
    rm -f -- "$rfb_socket"
    # Disable both RFB TCP listeners, including the independent IPv6 listener.
    if x11vnc -display :99 -nopw -rfbport 0 -rfbportv6 0 -xkb -forever -shared \
      -noxdamage -unixsock "$rfb_socket"; then
      status=0
    else
      status=$?
    fi
    echo "Managed preview x11vnc exited with status $status; restarting in 1s" >&2
    sleep 1
  done
) 5<&- 6>&- &
chromium --no-sandbox --kiosk --disable-gpu --disable-background-networking \
  --no-first-run --no-default-browser-check "${network_flags[@]}" \
  --window-size=1280,720 --window-position=0,0 --user-data-dir="$control_dir/profile" \
  --remote-debugging-pipe --app=about:blank 3<&5 4>&6 5<&- 6>&- &
exec 5<&- 6>&-
wait -n
