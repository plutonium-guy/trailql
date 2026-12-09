#!/usr/bin/env bash
# Build the browser converter into web/pkg, then serve web/ with any static
# file server, e.g. `python3 -m http.server -d web 8000`.
set -euo pipefail
cd "$(dirname "$0")/../wasm"
# Keep this machine's home directory out of the panic messages in the binary.
RUSTFLAGS="--remap-path-prefix=$HOME=/build" wasm-pack build --release --target web --out-dir ../web/pkg --no-typescript
rm -f ../web/pkg/.gitignore ../web/pkg/package.json
