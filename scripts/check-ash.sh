#!/usr/bin/env bash
# Run Ash's existing live public protocol tests against a disposable local server.
set -euo pipefail
cd "$(dirname "$0")/.."
ash="$(cd "${ASH_SOURCE:-../ash}" && pwd)"
cargo build --locked
scratch="$(mktemp -d)"
pid=''
cleanup() {
    if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
    rm -r -- "$scratch"
}
trap cleanup EXIT
trap 'exit 130' INT TERM
port="${ASH_TEST_PORT:-17626}"
env -u ASH_CLOUD_LAN -u ASH_CLOUD_BACKUP_DIR target/debug/ash-cloud start --port "$port" --data-dir "$scratch" > "$scratch/server.log" 2>&1 &
pid=$!
export ASH_SHARE_TEST_ORIGIN="http://127.0.0.1:$port"
for i in {1..100}; do
    if ! kill -0 "$pid" 2>/dev/null; then cat "$scratch/server.log"; exit 1; fi
    if grep -q 'Local console' "$scratch/server.log" && curl -fsS "$ASH_SHARE_TEST_ORIGIN/health" >/dev/null; then break; fi
    sleep .1
done
grep -q 'Local console' "$scratch/server.log" || { cat "$scratch/server.log"; exit 1; }
cd "$ash"
node_modules/.bin/esbuild services/share/worker.test.ts --bundle --platform=node --format=esm | node --input-type=module -
