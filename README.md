# astro-pipe

Select a set of astrophotos. Get one finished image. Everything runs on your phone or computer; photos are never uploaded.

Status: early development. Stacking and editing work on the command line. The current web page is a phone performance test.

## Layout

| Path | Content |
|---|---|
| `core/` | Decoding, stacking and editing (Rust, no I/O) |
| `cli/` | Command-line tool |
| `synth/` | Synthetic star frames with known truth, for tests |
| `wasm/` | Browser bindings |
| `web/` | Web app |
| `bench/` | Comparison with Siril |

## Build

Requires Rust and Node 22.

```sh
cargo test --workspace      # tests
npm ci --prefix web
scripts/build-wasm.sh       # compiles core/ to WebAssembly
npm run dev --prefix web    # local web app
```

## Command line

```sh
cargo run --release -p astro-pipe -- FOLDER_OR_FILES... -o result
```

Writes `result.jpg`, `result.tif` (16-bit) and `result.fits` (linear stack).
