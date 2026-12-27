# astro-pipe

Stacking and editing for astrophotography in one app: from the photos of a night to the finished picture. It runs in the browser of a phone or computer; photos are never uploaded.

Web app: https://astro-pipe.vercel.app. Install it from the browser menu to use it without a network.

Status: early version. Tests use synthetic photos and one real session.

## Use

1. Select all photos of one session (RAW, FITS, TIFF or JPEG), and the app stacks them. Or open one finished picture.
2. Start from a look, then change the tools: sky, light, colour, stars, crop. Undo and redo work for every step.
3. Save as JPEG, 16-bit TIFF, or as unedited 32-bit TIFF or FITS for other programs.

## Stacking

| Result | Use |
|---|---|
| Automatic | Finds out if the photos show a landscape |
| Sky | Milky Way, nebulae, galaxies, star clusters |
| Sky and landscape | Both sharp, without a hand-made mask. Paint a line to correct the border |
| Star trails | Lines without gaps above a sharp landscape, with an optional comet effect |

No settings are necessary. Expert options: outlier rejection, star width, weights, dark, flat and bias photos, a list with the measured values of each photo, and another stack without a new measurement.

Method and measurements: [docs/stacking.md](docs/stacking.md). Comparison with Siril, DeepSkyStacker, ASTAP and an emulation of Sequator: [bench/README.md](bench/README.md).

## Editing

| Tool | Why a general photo editor does not have it |
|---|---|
| Light pollution removal | Fits the sky glow and ignores nebulae |
| Dark corner repair | Learns the lens loss from the sky, without flat frames |
| Colour | Balanced on the average star, not on grey objects |
| Faint detail | Curve that lifts nebulae and keeps star colours |
| Histogram | Black point, midtone and white point per colour, on 32-bit values, with zoom into the shadows |
| Nebula contrast, bright cores | Work between the stars, so stars get no dark rings |
| Star size, star brightness | Act on stars only; zero brightness removes them |
| Landscape brightness | Acts on the ground only |

Nothing is invented: there is no generative AI.

Limits of this version: one picture at a time, no brushes or layers, and the zoom shows a reduced preview. Pictures above 26 megapixels are reduced.

Stacking needs up to 2 GB of free storage for 12 MP photos.

## Layout

| Path | Content |
|---|---|
| `core/` | Opening, stacking and editing (Rust, no I/O) |
| `cli/` | Command-line tool |
| `synth/` | Synthetic star frames with known truth, for tests |
| `wasm/` | Browser bindings |
| `web/` | Web app |
| `lab/` | Scores of the stacker against the exact scene |
| `bench/` | Comparison with other programs |
| `docs/` | Method and literature study |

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

Writes `result.jpg`, `result.tif` (16-bit), `result.fits` and `result-linear.tif` (linear stack, 32-bit). `--help` lists the options.
