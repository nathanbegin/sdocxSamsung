#!/usr/bin/env bash
# Compile le moteur (sans l'interface graphique) pour la fonction Vercel Linux.
set -euo pipefail
if ! command -v cargo >/dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
fi
# shellcheck disable=SC1091
source "$HOME/.cargo/env"
cargo build --release --no-default-features
mkdir -p bin
cp target/release/sdocx2pdf bin/sdocx2pdf
ls -la bin
