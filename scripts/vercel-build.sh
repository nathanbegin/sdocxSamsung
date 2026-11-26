#!/usr/bin/env bash
# Compile le moteur (sans l'interface graphique) pour la fonction Vercel Linux.
set -euo pipefail
# Toolchain récente installée à part (celle de l'image peut être absente ou trop ancienne).
export CARGO_HOME=/tmp/cargo RUSTUP_HOME=/tmp/rustup
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path --profile minimal --default-toolchain stable
export PATH="$CARGO_HOME/bin:$PATH"
cargo --version
cargo build --release --no-default-features
mkdir -p bin
cp target/release/sdocx2pdf bin/sdocx2pdf
ls -la bin
