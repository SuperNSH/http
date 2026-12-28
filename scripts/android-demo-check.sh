#!/usr/bin/env bash
set -euo pipefail
apk=$(find "$1" -name '*.apk' | head -n 1)
id=dev.supernsh.http.demo
log="$(dirname "$0")/../tools/echo-server/.runtime.log"

report() {
  pid=$(adb shell pidof "$id" | tr -d '\r') || true
  echo "--- process of $id: ${pid:-not running}"
  echo "--- health from the device's own shell, by both routes"
  for host in 127.0.0.1 10.0.2.2; do
    echo "$host: $(adb shell "printf 'GET /health HTTP/1.0\r\n\r\n' | nc -w 5 $host 8123" 2>&1 | tail -n 1)"
  done
  echo "--- manifest"
  adb shell dumpsys package "$id" | grep -E 'INTERNET|flags=|versionName' || true
  echo "--- screen"
  adb shell uiautomator dump /sdcard/nsh-http-ui.xml >/dev/null 2>&1 || true
  adb shell cat /sdcard/nsh-http-ui.xml 2>/dev/null | grep -oE '(text|content-desc)="[^"]+"' || true
  echo "--- app log"
  if [ -n "$pid" ]; then
    adb logcat -d --pid="$pid" | tail -n 120 || true
  fi
  echo "--- system log about the app"
  adb logcat -d | grep -E "$id|AndroidRuntime|F DEBUG|FATAL|CLEARTEXT|Cleartext" | tail -n 80 || true
  echo "--- last requests at the echo server"
  tail -n 10 "$log" || true
}

adb install "$apk"
before=$(grep -c '"/health"' "$log" || true)
adb logcat -c || true
adb shell am start -W -n "$id/com.longbridge.nsh.AppActivity"
for _ in $(seq 1 60); do
  now=$(grep -c '"/health"' "$log" || true)
  if [ "$now" -gt "$before" ]; then
    echo "the packaged demo reached the echo server over http://"
    exit 0
  fi
  sleep 1
done
echo "the packaged demo never reached the echo server"
report
exit 1
