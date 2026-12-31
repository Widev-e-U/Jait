#!/bin/sh
# Test-only attached client. The host clears the environment and supplies an
# empty, private directory. Only the hard-coded loopback fixture is loaded.
set -eu
test "$5" = start && test "$6" = --attach && test "$7" = --interactive || exit 1
export HOME="$PWD"
exec ./chromium --headless --no-sandbox --no-first-run --no-default-browser-check \
  --user-data-dir="$PWD/profile" --disable-extensions --disable-background-networking \
  --disable-component-update --disable-crash-reporter --disable-sync \
  --host-resolver-rules='MAP * ~NOTFOUND, EXCLUDE 127.0.0.1' \
  --window-size=1024,640 --remote-debugging-pipe about:blank 3<&0 4>&1 </dev/null >/dev/null
