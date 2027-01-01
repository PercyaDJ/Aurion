#!/usr/bin/env bash
# Aurion Studio (PC) : dist/aurion-studio-windows.exe et dist/aurion-studio-linux,
# un seul fichier chacun, sans rien à installer.
set -euo pipefail
cd "$(dirname "$0")/.."

command -v x86_64-w64-mingw32-gcc >/dev/null || sudo apt-get install -y gcc-mingw-w64-x86-64
TARGET_DIR=${CARGO_TARGET_DIR:-target}
cargo build --release --locked --bin aurion-studio --target x86_64-pc-windows-gnu --target x86_64-unknown-linux-musl
mkdir -p dist
install -m 0755 "$TARGET_DIR/x86_64-pc-windows-gnu/release/aurion-studio.exe" dist/aurion-studio-windows.exe
install -m 0755 "$TARGET_DIR/x86_64-unknown-linux-musl/release/aurion-studio" dist/aurion-studio-linux
# Only what Windows itself provides: otherwise "DLL not found" on another PC
if x86_64-w64-mingw32-objdump -p dist/aurion-studio-windows.exe | grep -iE 'DLL Name: (lib|vcruntime)'; then
  echo "aurion-studio-windows.exe demande une DLL absente de Windows"; exit 1
fi
dist/aurion-studio-linux --version
(cd dist && for f in aurion-studio-windows.exe aurion-studio-linux; do sha256sum "$f" > "$f.sha256"; done)
echo "✅ dist/aurion-studio-windows.exe et dist/aurion-studio-linux"
