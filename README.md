# astro-pipe

A photo editor made only for astrophotography. It runs in the browser of a phone or computer; photos are never uploaded.

Web app: https://astro-pipe.vercel.app. Install it from the browser menu to use it without a network.

Status: early version. Tests use synthetic photos.

## Use

1. Open one picture: JPEG, PNG, TIFF, FITS or RAW (DNG). A stack in TIFF or FITS keeps the most detail.
2. Start from a look, then change the tools: sky, light, colour, stars, crop. Undo and redo work for every step.
3. Save as JPEG or 16-bit TIFF.

| Tool | Why a general photo editor does not have it |
|---|---|
| Light pollution removal | Fits the sky glow and ignores nebulae |
| Dark corner repair | Learns the lens loss from the sky, without flat frames |
| Colour | Balanced on the average star, not on grey objects |
| Faint detail | Curve that lifts nebulae and keeps star colours |
| Histogram | Black point, midtone and white point per colour, on 32-bit values, with zoom into the shadows |
| Nebula contrast, bright cores | Work between the stars, so stars get no dark rings |
| Star size, star brightness | Act on stars only; zero brightness removes them |
| Layers | Masks that find stars, nebulae or empty sky by themselves |

Nothing is invented: there is no generative AI. The one decoration is the star spikes layer, which draws rays and says so.

### Layers

A layer changes the picture below it and stays open to change. It has a strength, a blend mode and a mask. The mask acts on everything, stars, bright stars, nebulae, empty sky or bright areas, and you can paint it by hand.

| Group | Layers |
|---|---|
| Light and colour | Curves (points, arcsinh presets, sky, grey and white picker), levels, colour, channel mixer, single colour |
| Clean | Gradient removal, noise and colour blotches, banding, blue halos |
| Shape | Sharpen or soften, star size and light, star spikes |

Actions add ready-made layers, such as "Enhance nebulae, reduce stars" or "Hydrogen (Ha) false colour". The look "By hand" starts with the dark picture as recorded, for a stretch with your own curves. You can save your tools and layers as a look for other pictures. The history returns to any step.

Limits of this version: one picture at a time, so no exposure blending and no colour picture from separate filter files. Also, the zoom shows a reduced preview. Pictures above 26 megapixels are reduced.

The app can also stack RAW photos of one session first. This needs up to 1.5 GB of free storage for 12 MP photos.

## Layout

| Path | Content |
|---|---|
| `core/` | Opening, stacking and editing (Rust, no I/O) |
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
