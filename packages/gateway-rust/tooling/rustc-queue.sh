#!/bin/bash
# Rustc wrapper that admits one jait_gateway compile at a time per checkout.
#
# Cargo runs `<wrapper> <rustc> <args...>`; with clippy it is
# `<wrapper> <clippy-driver> <rustc> <args...>`. A jait_gateway compile peaks
# near 7 GB (the lib unit-test target). Loops that start two from different
# terminals, worktrees, frozen copies or target directories exhaust RAM and
# swap, and each compile then stalls in memory.high throttling for hours.
# Other crates pass straight through. `flock --no-fork` hands the lock to the
# deadline monitor, which kills the compiler and its process group on timeout.
#
# The Rust runners and scripts/artifact-retention.py set RUSTC_WRAPPER to this
# file; install-rustc-queue.sh extends it to every Cargo build of this user.
# Linked worktrees and the frozen copies inside them share the main checkout's
# lock. JAIT_RUSTC_QUEUE=off bypasses it; JAIT_RUSTC_QUEUE_LOCK moves the lock.
# A setup problem runs the compiler unqueued instead of failing the build.
# Both stages use Bash because dash drops Cargo keys like CARGO_BIN_EXE_jait-gateway.

if [ "$1" = --admitted ]; then
  # Second stage, under the lock: --admitted <lock> <requested at> <waited|free> <limit>.
  lock=$2
  waited=$(($(date +%s) - $3))
  [ "$4" = waited ] && printf '[rust queue] admitted after %ss\n' "$waited" >&2
  limit=$5
  shift 5
  check= test= binary= out= previous=
  for argument in "$@"; do
    case $argument in
      --test) test=1 ;;
      --emit=*link*) ;;
      --emit=*) check=1 ;;
    esac
    [ "$previous" = --crate-type ] && [ "$argument" = bin ] && binary=1
    [ "$previous" = --out-dir ] && out=$argument
    previous=$argument
  done
  case $1 in
    *clippy-driver*) mode=clippy ;;
    *) mode=${check:+check}; mode=${mode:-build} ;;
  esac
  target=lib
  [ -n "$binary" ] && target=bin
  [ -n "$test" ] && target='lib unit tests'
  # rustc on Linux can retain large front-end allocations while LLVM runs.
  # Return those pages promptly in the runner's non-incremental gateway unit
  # test builds. This applies only to the compiler, never to the test process.
  if [[ $mode == build && -n $test && -z $binary && -n ${JAIT_RUST_BUILD_QUEUE_HELD:-} &&
        ${CARGO_PKG_NAME:-} == jait-gateway && ${CARGO_INCREMENTAL:-} == 0 &&
        -z ${MALLOC_CONF+x} ]]; then
    export MALLOC_CONF='narenas:1,dirty_decay_ms:0,muzzy_decay_ms:0'
  fi
  summary="pid $$ since $(date -u +%H:%M:%SZ): $mode of $target in $PWD${out:+ -> $out}"
  printf '%s\n' "$summary" 2>/dev/null >"$lock.holder"
  log=$lock.log
  if [ -f "$log" ] && [ "$(wc -c <"$log")" -gt 1048576 ]; then mv -f "$log" "$log.1"; fi
  printf '%s deadline=%ss waited=%ss %s\n' "$(date -u +%FT%TZ)" "$limit" "$waited" "$summary" 2>/dev/null >>"$log"
  exec timeout --verbose --signal=KILL "${limit}s" "$@"
fi

heavy=
previous=
for argument in "$@"; do
  if [ "$previous" = --crate-name ]; then
    [ "$argument" = jait_gateway ] && heavy=1
    break
  fi
  previous=$argument
done
if [ -z "$heavy" ] || [ "${JAIT_RUSTC_QUEUE:-}" = off ]; then exec "$@"; fi

case $0 in
  /*) self=$0 ;;
  */*) self=$(cd "${0%/*}" 2>/dev/null && pwd)/${0##*/} ;;
  *) exec "$@" ;;
esac
[ -f "$self" ] || exec "$@"
lock=${JAIT_RUSTC_QUEUE_LOCK:-}
if [ -z "$lock" ]; then
  root=$(cd "${self%/*}/../../.." 2>/dev/null && pwd) || exec "$@"
  common=$(env -u GIT_DIR -u GIT_WORK_TREE -u GIT_COMMON_DIR \
    git -C "$root" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)
  case $common in */.git) root=${common%/.git} ;; esac
  lock=$root/.jait/artifacts/gateway-rust/rustc-heavy.lock
fi
command -v flock >/dev/null 2>&1 || exec "$@"
mkdir -p "${lock%/*}" 2>/dev/null || exec "$@"
{ : >>"$lock"; } 2>/dev/null || exec "$@"
flock --help 2>&1 | grep -q -- --no-fork || exec "$@"
wait_limit=${JAIT_RUST_QUEUE_WAIT_SECONDS-900}
compile_limit=${JAIT_RUSTC_TIMEOUT_SECONDS-1800}
if ! [[ $wait_limit =~ ^[1-9][0-9]{0,2}$ ]] || (( wait_limit > 900 )); then
  printf '[rust queue] JAIT_RUST_QUEUE_WAIT_SECONDS must be a whole number from 1 to 900 seconds\n' >&2
  exit 2
fi
if ! [[ $compile_limit =~ ^[1-9][0-9]{0,3}$ ]] || (( compile_limit > 1800 )); then
  printf '[rust queue] JAIT_RUSTC_TIMEOUT_SECONDS must be a whole number from 1 to 1800 seconds\n' >&2
  exit 2
fi
contended=free
if ! flock --nonblock "$lock" true 2>/dev/null; then
  contended=waited
  holder=$(cat "$lock.holder" 2>/dev/null)
  printf '[rust queue] waiting for the jait_gateway compile slot%s (up to %ss, exit 75 if still busy)\n' "${holder:+ held by $holder}" "$wait_limit" >&2
fi
exec flock --exclusive --no-fork --timeout "$wait_limit" --conflict-exit-code 75 \
  "$lock" /bin/bash "$self" --admitted "$lock" "$(date +%s)" "$contended" "$compile_limit" "$@"
