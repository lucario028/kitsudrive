#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
cargo build --release
mkdir -p "$ROOT/dist"
install -m 755 "$ROOT/target/release/openlist-descargas" "$ROOT/dist/openlist-descargas"
cp "$ROOT/packaging/openlist-descargas.desktop" "$ROOT/dist/"
cp "$ROOT/packaging/install.sh" "$ROOT/dist/"
cp "$ROOT/assets/openlist-descargas.svg" "$ROOT/dist/"
echo "Listo: $ROOT/dist/openlist-descargas"
