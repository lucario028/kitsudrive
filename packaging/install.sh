#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PREFIX="${PREFIX:-$HOME/.local}"
BIN_DIR="$PREFIX/bin"
APP_DIR="$PREFIX/share/applications"
ICON_DIR="$PREFIX/share/icons/hicolor/scalable/apps"

BIN_SRC=""
if [[ -x "$ROOT/target/release/openlist-descargas" ]]; then
  BIN_SRC="$ROOT/target/release/openlist-descargas"
elif [[ -x "$ROOT/openlist-descargas" ]]; then
  BIN_SRC="$ROOT/openlist-descargas"
elif [[ -x "$ROOT/dist/openlist-descargas" ]]; then
  BIN_SRC="$ROOT/dist/openlist-descargas"
else
  echo "No se encontró el ejecutable. Compila primero con: cargo build --release" >&2
  exit 1
fi

mkdir -p "$BIN_DIR" "$APP_DIR" "$ICON_DIR"
install -m 755 "$BIN_SRC" "$BIN_DIR/openlist-descargas"
install -m 644 "$ROOT/packaging/openlist-descargas.desktop" "$APP_DIR/openlist-descargas.desktop"
if [[ -f "$ROOT/assets/openlist-descargas.svg" ]]; then
  install -m 644 "$ROOT/assets/openlist-descargas.svg" "$ICON_DIR/openlist-descargas.svg"
fi

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
fi

echo "Instalado en $BIN_DIR/openlist-descargas"
echo "Ábrelo desde el menú de aplicaciones o ejecuta: openlist-descargas"
echo "Si el comando no se encuentra, agrega $BIN_DIR a tu PATH."
