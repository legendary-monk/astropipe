# astro-pipe

Stacking and editing for astrophotography in one app: from the photos of a night to the finished picture. It runs in the browser of a phone or computer; photos are never uploaded.

Web app: https://astro-pipe.vercel.app. Install it from the browser menu to use it without a network.

Status: early version. Tests use synthetic photos and four real sessions, none of them from a phone.

## Use

1. The start page has two ways. "Stack photos" opens the stacker: select all photos of one session (RAW, FITS, TIFF or JPEG). "Edit a picture" opens one picture in the editor: JPEG, PNG, TIFF, FITS or RAW (DNG). A stack in TIFF or FITS keeps the most detail.
2. After a stack, compare the picture with one of its photos. Then continue in the editor, or download a TIFF: 16-bit and ready to view, or 32-bit linear for other programs. The editor gets the full 32-bit stack without a file.
3. Choose "Stretch by hand" for a dark stack, or start from an automatic look.
4. Make passes until the picture is right. Then use layers, actions and crop.
5. Save as JPEG, 16-bit TIFF, or as unedited 32-bit TIFF or FITS for other programs.

The editor is designed for a tablet and a desktop browser. It also works on a phone.

### Stacking

| Result | Use |
|---|---|
| Automatic | Finds out if the photos show a landscape |
| Sky | Milky Way, nebulae, galaxies, star clusters |
| Sky and landscape | Both sharp, without a hand-made mask. Paint a line to correct the border |
| Star trails | Lines without gaps above a sharp landscape, with an optional comet effect |

No settings are necessary. While the app works, the picture grows on the screen with the measured values of each photo, the fall of the noise and the path of the stars. After it, a table shows star width, roundness, sky, noise, stars and weight of each photo. There you leave photos out, choose the base photo, and stack again without a new measurement. Exact settings: outlier limits, size (half, full, or double with drizzle), star width and weights.

**Dark, flat and bias photos** have their own buttons below "Choose photos". Add them first, because the stack starts when you choose the photos. You can also add or change them later under "Stack again". FITS files of astronomy cameras name their kind, so you can choose or drop the whole folder and the app sorts it. A dark with another ISO is not used, and the flats still count. With bias photos, a dark with another exposure time is adapted. A note tells what was not used, and why.

Method and measurements: [docs/stacking.md](docs/stacking.md). Comparison with Siril, DeepSkyStacker, ASTAP and Sequator: [bench/README.md](bench/README.md).

### Stretch in passes

A faint object needs many small stretches. Each pass works on the result of the pass before it.

1. Open Levels, Curves or Hyperbolic. The histogram shows the input of this pass, with zoom into the shadows.
2. Set the pass. The picture shows the result, and the panel shows how much is lost to black and white.
3. Press "Apply and next pass". Repeat.

A steep stretch makes colours pale. The switch "Keep the colours" holds them, and it is on at the start. All passes stay in a strip below the picture. Open an old pass to change it; the later passes are calculated again. You can save levels, curves and hyperbolic settings as presets, and a full set of passes and layers as a look for other pictures.

| Pass | Controls |
|---|---|
| Levels | Black, midtone, white and output, for all colours or one; sky, grey and white picker; automatic |
| Curves | Points with typed values, arcsinh presets, one curve per colour |
| Hyperbolic | Generalised hyperbolic stretch: strength, centre, and protection for shadows and highlights |

### Tools for astrophotography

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
| Layers | Masks that find stars, nebulae or empty sky by themselves |

Nothing is invented: there is no generative AI. Two tools are decoration and say so: the star spikes layer draws rays, and star glow adds halos.

### Layers

Each pass is a layer. A layer changes the picture below it and stays open to change. It has a strength, a blend mode and a mask. The mask acts on everything, stars, bright stars, nebulae, empty sky or bright areas. You can also paint it with a brush or draw it with the lasso.

| Group | Layers |
|---|---|
| Light and colour | Levels, curves, hyperbolic, colour, channel mixer, single colour |
| Clean | Gradient removal, noise and colour blotches, banding, blue halos |
| Nebula | Nebula (lifts, sharpens and colours it without the stars), bright core |
| Shape | Sharpen or soften, stars (size, light, colour), star spikes |

The colour layer changes all colours or only one, such as the reds of a nebula, and leaves the noise of the empty sky alone.

Actions add ready-made layers, such as "Enhance nebulae, reduce stars" or "Hydrogen (Ha) false colour". The history returns to any step, and a snapshot keeps a state by name.

Limits of this version: one picture at a time, so no exposure blending and no colour picture from separate filter files. The editor works on a small copy and shows the real pixels of the picture when you zoom in. Pictures above 26 megapixels are reduced.

More tools after the first stack:

| Tool | What it does |
|---|---|
| Follow a comet | You mark the comet in two photos. The comet and the stars are both sharp |
| Aligned photos | Saves each photo with the same position and brightness, for a time-lapse |
| Star map | Finds the place of the picture in the sky without a network, and draws constellations, names, nebulae and a grid |
| Deblur | Makes stars smaller and rounder, from their measured shape. No neural network |
| Star glow | Decoration: a soft halo around bright stars |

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

Writes `result.jpg`, `result.tif` (16-bit), `result.fits` and `result-linear.tif` (linear stack, 32-bit). `--help` lists the options. `--follow PHOTO:X,Y PHOTO:X,Y` follows a comet that you mark in two photos. `--aligned FOLDER` writes each photo with the same position and look, for a time-lapse. `--map` finds the place on the sky and writes `result-map.json` with constellations, stars and nebulae ([docs/starmap.md](docs/starmap.md)).
