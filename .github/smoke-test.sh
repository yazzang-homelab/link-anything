#!/usr/bin/env bash
# Starts a freshly built host without a screen and checks that it answers and serves the web app.
# Usage: smoke-test.sh <binary>
set -euo pipefail

exe=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
work=$(mktemp -d)
url=http://127.0.0.1:18484
mkdir "$work/config" "$work/share"

"$exe" --version
"$exe" host --bind 127.0.0.1:18484 --backend headless \
  --config-dir "$work/config" --share "$work/share" >"$work/log" 2>&1 </dev/null &
host=$!
trap 'kill "$host" 2>/dev/null || true' EXIT

for _ in $(seq 60); do
  if curl -fsS "$url/api/health" 2>/dev/null; then ok=1; break; fi
  sleep 0.5
done
if [ -z "${ok:-}" ]; then
  echo "The host did not start:"
  cat "$work/log"
  exit 1
fi
echo
curl -fsS "$url/" | grep -qi '<!doctype html>'
"$exe" devices --code --config-dir "$work/config" | grep -Eq '[0-9]{5}-?[0-9]{5}'
echo "The host starts, serves the web app and answers commands."
