# astro-pipe

Select a set of astrophotos. Get one finished image. Everything runs on your phone or computer; photos are never uploaded.

Web app: https://astro-pipe.vercel.app. Install it from the browser menu to use it without a network.

Status: early development. Tests use synthetic photos. One real session stacked correctly, but lens shading and coloured rings spoiled the picture; the correction for both is not yet tested on real photos.

The order of work follows normal astrophotography: correct the sensor and the lens, align, stack without satellites and defects, level the sky, balance the colours on the stars, reduce noise, then brighten. Nothing is invented: there is no generative AI.

## Use

1. Select all RAW photos (DNG) of one session. JPEG files are not supported.
2. Keep the page open. If the browser stops it, select the same photos again to continue.
3. Adjust the sliders if needed, then save the picture.

The app needs up to 1.5 GB of free storage for 12 MP photos while it works, and keeps the last picture (about 320 MB).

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
