#!/usr/bin/env bash
# Собирает веб-версию в src/webapp: оттуда её отдаёт сервер по адресу /rust/.
# Нужны: rustup target add wasm32-unknown-unknown; cargo install wasm-bindgen-cli (той же версии, что в Cargo.toml).
set -e
cd "$(dirname "$0")/.."
cargo build --release --lib --target wasm32-unknown-unknown
out=../src/webapp
mkdir -p "$out"
wasm-bindgen --target web --no-typescript --out-dir "$out" target/wasm32-unknown-unknown/release/loomagram_app.wasm
cp web/index.html "$out/index.html"
ls -l "$out"
