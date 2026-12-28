#!/usr/bin/env bash
set -euo pipefail
target=$1
shift
root=$(cd "$(dirname "$0")/.." && pwd)
server_log="$root/tools/echo-server/.runtime.log"
port=${ECHO_PORT:-8123}
if [ "$target" = android ]; then
  adb reverse "tcp:8123" "tcp:$port"
fi
for app in tsx-app demo; do
  cd "$root/examples/$app"
  out=$(mktemp)
  nsh test tests/live/*.test.ts --target "$target" "$@" 2>&1 | tee "$out"
  if grep -q "SKIP (live)" "$out"; then
    echo "a live test of $app was skipped on $target"
    exit 1
  fi
done
for route in /stream /bytes/2048 /multipart /sse /redirect/refused /slow; do
  if ! grep -q "\"$route\"" "$server_log"; then
    echo "no request for $route reached the echo server from $target"
    exit 1
  fi
done
