#!/usr/bin/env bash
# Build the browser converter into web/pkg, then serve web/ with any static
# file server, e.g. `python3 -m http.server -d web 8000`.
set -euo pipefail
cd "$(dirname "$0")/../wasm"
# Keep this machine's directories out of the panic messages in the binary.
ROOT="$(cd .. && pwd)"
RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$ROOT=/trailql" wasm-pack build --release --target web --out-dir ../web/pkg --no-typescript
rm -f ../web/pkg/.gitignore ../web/pkg/package.json
