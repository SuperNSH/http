#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(cargo metadata --no-deps --format-version 1 | jq -er '.packages[] | select(.name == "nsh-http") | .version')
package=$PWD/target/package/nsh-http-$version
if [ ! -d "$package" ]; then
  [ -f "$package.crate" ] || { echo "missing $package.crate; run scripts/publish-crates.sh verify first" >&2; exit 1; }
  tar xzf "$package.crate" -C target/package
fi

app=$(mktemp -d)
trap 'rm -rf "$app"' EXIT
cd "$app"
echo '{ "name": "consumer", "id": "dev.supernsh.consumer", "entry": "App.tsx" }' > nsh.json
cat > App.tsx <<'TSX'
import { mount, Text } from "nsh";
import { createClient, HttpError, Monitor } from "nsh-http";

const client = createClient({ baseUrl: "http://127.0.0.1:8123" });
const monitor = new Monitor({ capacity: 2 });
const label = `${typeof client.get}:${typeof HttpError}:${typeof monitor.events}`;

mount(() => <Text>{label}</Text>);
TSX
nsh init .
nsh add --path "$package"
nsh check
grep -q 'export \* from' .nsh/types/nsh-http.d.ts
grep -q 'tsx/index' .nsh/types/nsh-http.d.ts
nsh build
sed -i.bak 's/createClient/createClientt/g' App.tsx
if nsh check > check.log 2>&1; then echo "nsh check accepted a misspelled import" >&2; exit 1; fi
grep -q "createClientt" check.log
