#!/usr/bin/env bash
set -euo pipefail
apk=$(find "$1" -name '*.apk' | head -n 1)
log="$(dirname "$0")/../tools/echo-server/.runtime.log"
adb install "$apk"
before=$(grep -c '"/health"' "$log" || true)
adb shell monkey -p dev.supernsh.http.demo -c android.intent.category.LAUNCHER 1
for _ in $(seq 1 60); do
  now=$(grep -c '"/health"' "$log" || true)
  if [ "$now" -gt "$before" ]; then
    echo "the packaged demo reached the echo server over http://"
    exit 0
  fi
  sleep 1
done
echo "the packaged demo never reached the echo server"
adb logcat -d -t 500 | grep -iE "cleartext|AndroidRuntime|nsh" | tail -50
exit 1
