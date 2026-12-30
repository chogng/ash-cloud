#!/usr/bin/env bash
# Backwards compatible entry point for existing release automation.
set -euo pipefail
exec "$(dirname "$0")/../deploy/build-target.sh" "$@"
