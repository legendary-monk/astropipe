# astro-pipe

Select a set of astrophotos. Get one finished image. Everything runs on your phone or computer; photos are never uploaded.

Status: early development. The current web page is a phone performance test.

## Layout

| Path | Content |
|---|---|
| `core/` | Decoding, stacking and editing (Rust, no I/O) |
| `synth/` | Synthetic star frames with known truth, for tests |
| `wasm/` | Browser bindings |
| `web/` | Web app |

## Build

Requires Rust and Node 22.

```sh
cargo test --workspace      # tests
npm ci --prefix web
scripts/build-wasm.sh       # compiles core/ to WebAssembly
npm run dev --prefix web    # local web app
```
