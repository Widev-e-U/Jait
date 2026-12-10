#!/bin/sh
# Route every Cargo build of this user through rustc-queue.sh, so only one
# jait_gateway compile runs at a time on this host, whatever starts it.
#
# Writes ~/.local/bin/jait-rustc-wrapper, a shim that delegates to this
# checkout's queue and runs rustc directly if the checkout disappears, and sets
# build.rustc-wrapper in $CARGO_HOME/config.toml. Running it again is a no-op.
# Undo: delete the rustc-wrapper line from that config file.
set -eu

queue=$(cd "$(dirname "$0")" && pwd)/rustc-queue.sh
[ -f "$queue" ] || { echo "install-rustc-queue: missing $queue" >&2; exit 1; }
case $queue in *"'"*) echo "install-rustc-queue: unsupported path $queue" >&2; exit 1 ;; esac
bin=${JAIT_RUSTC_WRAPPER_DIR:-$HOME/.local/bin}
shim=$bin/jait-rustc-wrapper
config=${CARGO_HOME:-$HOME/.cargo}/config.toml

existing=$(grep -E '^[[:space:]]*(build\.)?rustc-wrapper[[:space:]]*=' "$config" 2>/dev/null || true)
if [ -n "$existing" ] && [ "$existing" != "rustc-wrapper = \"$shim\"" ]; then
  echo "install-rustc-queue: $config already sets: $existing" >&2
  echo "Remove it or make that wrapper call $queue." >&2
  exit 1
fi

mkdir -p "$bin" "${config%/*}"
tmp=$(mktemp "$shim.XXXXXX")
cat >"$tmp" <<EOF
#!/bin/bash
# Written by install-rustc-queue.sh. Runs rustc directly if the queue is gone.
queue='$queue'
[ -f "\$queue" ] && exec /bin/bash "\$queue" "\$@"
exec "\$@"
EOF
chmod 755 "$tmp"
mv -f "$tmp" "$shim"

if [ -z "$existing" ]; then
  if grep -qE '^[[:space:]]*\[build\][[:space:]]*(#.*)?$' "$config" 2>/dev/null; then
    tmp=$(mktemp "$config.XXXXXX")
    awk -v line="rustc-wrapper = \"$shim\"" \
      '{ print } !done && /^[[:space:]]*\[build\][[:space:]]*(#.*)?$/ { print line; done = 1 }' "$config" >"$tmp"
    mv -f "$tmp" "$config"
  else
    { [ -s "$config" ] && echo; printf '[build]\nrustc-wrapper = "%s"\n' "$shim"; } >>"$config"
  fi
fi

if [ -n "${RUSTC_WRAPPER:-}${CARGO_BUILD_RUSTC_WRAPPER:-}" ]; then
  echo "install-rustc-queue: RUSTC_WRAPPER is set in this environment and overrides the config" >&2
fi
echo "Cargo builds now queue jait_gateway compiles through $shim ($config)."
