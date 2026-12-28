<div align="center">

<img src="docs/images/orion.jpg" alt="The Orion Nebula in red and blue, with a bright white core, stacked and edited with astro-pipe" width="100%">

# astro-pipe

**From a night of photos to one finished picture of the sky, in your browser.**

[![Licence: GPL v3 or later](https://img.shields.io/badge/licence-GPL--3.0--or--later-e5484d)](LICENSE)
[![CI](https://github.com/legendary-monk/astro-pipe/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/legendary-monk/astro-pipe/actions/workflows/ci.yml)
[![Web app](https://img.shields.io/badge/web_app-open-3e63dd)](https://astro-pipe.vercel.app)

[**Open the app**](https://astro-pipe.vercel.app) · [Guide](docs/guide.md) · [How it works](docs/stacking.md) · [Measurements](bench/README.md)

</div>

*Orion Nebula, 130 photos of 30 seconds, stacked and edited with astro-pipe. Raw photos: [Tom Davenport](https://doi.org/10.5281/zenodo.25019600), CC BY 4.0.*

One photo of the night sky is mostly noise. astro-pipe finds the stars in all your photos, lines them up, leaves out the bad data, and adds up the light. Then it helps you bring out what is hidden in the result.

- **Private.** Your photos stay on your device. There is no upload and no account.
- **Nothing to install.** It runs on a computer, a tablet or a phone. Install it from the browser menu to use it without a network.
- **Honest.** No generative AI. The app draws no stars and no nebulae that your camera did not record. The few decorative effects say that they are decoration.
- **Free and open.** GPL-3.0-or-later.

## Start

1. Open [astro-pipe.vercel.app](https://astro-pipe.vercel.app).
2. Choose all photos of one session: RAW, FITS, TIFF or JPEG. Dark, flat and bias photos are optional.
3. Watch the picture grow while the app stacks.
4. Edit the result, then save it as JPEG, TIFF or FITS.

You already have a stack from another program? Open it as one picture and go directly to the editor.

## What it does

| | |
|---|---|
| **Sky** | Milky Way, nebulae, galaxies and star clusters. Satellites, clouds and bad photos are found and left out |
| **Sky and landscape** | Both are sharp, without a mask made by hand |
| **Star trails** | Lines without gaps above a sharp landscape |
| **Comets** | Mark the comet in two photos. The comet and the stars are both sharp |
| **Star map** | Finds the place of your picture in the sky without a network, and draws constellations and names |
| **Editing** | Stretch in small passes with a live histogram, layers that you can change at any time, and tools made for the night sky |

The [guide](docs/guide.md) describes every step.

## How good is it?

We measure it against Siril, DeepSkyStacker, ASTAP and Sequator, with the same photos and the best settings that we found. One example, a real night with clouds (star cluster M13, 55 photos):

| Program | Star signal against noise, higher is better | Time |
|---|---|---|
| **astro-pipe** | **166** | **29 s** |
| Siril 1.4.6 | 141 | 79 s |
| ASTAP | 124 | 79 s |
| Sequator 1.6.2 | 117 | 42 s |
| DeepSkyStacker 6.3.0 | 78 | 96 s |

astro-pipe leads here because it leaves out the cloudy photos by itself. When Siril gets the same 37 good photos, both are equal. All tests, also those that we do not win, are in [bench/README.md](bench/README.md).

**Status:** early version. It is tested with synthetic photos and a small number of real sessions, none of them from a phone. Please [report](https://github.com/legendary-monk/astro-pipe/issues) what goes wrong.

## Build

You need Rust and Node 22.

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
| `docs/` | Guide, method and literature study |

## Licence and credits

astro-pipe is free software: you can use, study, change and share it under the [GNU General Public License](LICENSE), version 3 or any later version. If you share a changed version, share its source under the same licence. There is no warranty.

Some parts have their own licence:

| Part | Source | Licence |
|---|---|---|
| Star map data | d3-celestial by Olaf Frohn, OpenNGC by Mattia Verga | BSD 3-Clause and CC BY-SA 4.0, see [NOTICE.md](core/src/starmap/data/NOTICE.md) |
| RAW decoder | [rawler](https://crates.io/crates/rawler) | LGPL-2.1 |
| Font of the web app | [National Park](https://github.com/benhoepner/National-Park) | [SIL Open Font License 1.1](web/public/font-licence.txt) |
| Picture of the Orion Nebula | Raw photos by Tom Davenport, ["OriginStack sample session"](https://doi.org/10.5281/zenodo.25019600). Changes: stacked, edited, cut and made smaller | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |

`Cargo.lock` and `web/package-lock.json` list all other libraries.
