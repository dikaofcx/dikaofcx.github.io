#!/usr/bin/env bash
# Builds the Rust renderer to wasm32 and copies it next to index.html.
set -euo pipefail

cd "$(dirname "$0")"
export PATH="${HOME}/.cargo/bin:${PATH}"

rustup target add wasm32-unknown-unknown >/dev/null 2>&1 || true
cargo build --release --target wasm32-unknown-unknown

cp target/wasm32-unknown-unknown/release/gh_live.wasm ./gh_live.wasm
printf 'built gh_live.wasm — %s\n' "$(du -h gh_live.wasm | cut -f1)"
