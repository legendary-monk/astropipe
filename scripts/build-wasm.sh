#!/usr/bin/env bash
# Compiles the Rust core to WebAssembly and writes the JS bindings to web/src/pkg.
# Installs missing tools, so it also works on a clean build server.
set -euo pipefail
cd "$(dirname "$0")/.."

if ! command -v cargo >/dev/null; then
  curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
  . "$HOME/.cargo/env"
fi
rustup target add wasm32-unknown-unknown

version=$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/^version = "\(.*\)"/\1/p')
tools="$PWD/target/tools/wasm-bindgen-$version"
if [ ! -x "$tools/wasm-bindgen" ]; then
  mkdir -p "$tools"
  name="wasm-bindgen-$version-x86_64-unknown-linux-musl"
  curl -sSfL "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/$version/$name.tar.gz" |
    tar -xz -C "$tools" --strip-components=1 "$name/wasm-bindgen"
fi

RUSTFLAGS="-C target-feature=+simd128" cargo build --release -p astro-wasm --target wasm32-unknown-unknown
"$tools/wasm-bindgen" --target web --out-dir web/src/pkg target/wasm32-unknown-unknown/release/astro_wasm.wasm
# Faint stars for the star map. The browser loads this file only for pictures of a small field.
cp core/src/starmap/data/deep.bin web/src/pkg/stars-deep.bin
ls -l web/src/pkg/astro_wasm_bg.wasm
