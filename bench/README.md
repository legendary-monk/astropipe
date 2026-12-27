# Comparison with other stacking programs

Date: 2026-12-27. Machine: 4 cores, no other load. All programs ran with the best settings that we found. None of them got dark or flat photos.

**Sequator 1.6.2 r2** (official download, 2026-12-27) ran under Wine 9.0 on Linux, as its author suggests for Linux users. It has no command line, so a script worked its window. `sequator_fits.py` takes back the curve and the colour matrix of its TIFF files, which are exact steps, so colours do not count as errors. FITS photos went through `fits_dng.py`, because Sequator cannot read them. Sequator is free for non-commercial use, so this repository does not contain it.

## What the numbers say

- **Sequator:** our star S/N is 14 to 17 % higher with synthetic photos and 42 % higher with the real M13 night, and our stars are narrower in all tests. With "Unify exposure" Sequator also left out 18 M13 photos by itself, so the cloudy photos do not explain the difference. Our time is shorter than that of its best setting. Its simple alignment is 1 to 2 seconds faster with 12 photos.
- **Sequator, three real nights with a wide lens:** our star S/N is 3 to 8 % higher. The lead is much smaller than with M13. With the Milky Way photos our stars are 5 % wider, and the time is equal.
- **Siril, good photos:** same depth and star width.
- **Siril, real night with clouds:** we are 18 to 19 % better because the app finds the cloudy photos by itself. **With the same 37 photos Siril is equal** (last rows of the M13 table). An expert who removes the bad photos by hand gets the same result.
- **Landscape:** Sequator got the true horizon as a mask, painted with its brush. Our mask is automatic. Our error is 29 % lower in the ground and 2 % lower in the sky, with 6 to 9 % narrower stars and 22 % more star S/N (20.4 against 16.7). In the pixels without stars next to the horizon, Sequator is 8 to 10 % better in two of three rings. With the stars, our error is 26 to 66 % lower in all three, because Sequator loses 21 to 33 % of the star light within 24 pixels of the horizon. We lose 5 to 7 %.
- **Satellites:** all programs remove nearly everything, also with 12 frames. Our residue is the lowest with 12 frames.
- **Time:** we are the fastest with 40 synthetic photos and with the 55 M13 photos. With 12 photos Sequator with simple alignment is faster. Our times include the edited picture.

## Real photos: M13, 55 x 30 s, Seestar S50 Pro, 2160x3840

| | Star S/N, green | Star S/N, all colours | Star width centre / corner | Time |
|---|---|---|---|---|
| **astro-pipe** (left out 18 photos: clouds) | **166** | **202** | **3.93** / 3.63 | **29 s** |
| Siril 1.4.6 | 141 | 170 | 3.96 / 3.63 | 79 s |
| Siril 1.4.6, drizzle | 138 | 170 | 4.04 / 3.64 | 95 s |
| ASTAP (left out 7) | 124 | 157 | 4.12 / 3.95 | 79 s |
| DeepSkyStacker 6.3.0 | 78 | 98 | 4.10 / 3.84 | 96 s |
| Sequator, select best pixels | 117 | 139 | 3.99 / 3.81 | 42 s |
| Sequator, also lens correction (complex) and equal exposure (left out 18) | 116 | 146 | 4.07 / 3.88 | 57 s |
| *Siril, only the 37 photos that astro-pipe chose* | 166 | 200 | 3.94 / 3.69 | 54 s |
| *Siril drizzle, the same 37 photos* | 157 | 193 | 3.97 / 3.66 | 71 s |

Data: COSMO — cosmo-astro.com, CC BY-NC 4.0. The photos are not part of this repository.

## Real photos: wide lens on a tripod

Measured by the owner of the project on 2026-12-27 with commit 30b606d, against Sequator 1.6.2. Star S/N is green.

| Scene | Photos | Star S/N, astro-pipe | Sequator | Time, astro-pipe | Sequator |
|---|---|---|---|---|---|
| Tree and Milky Way | 10 | **185** | 175 | **36 s** | 42 s |
| Farm machine and Milky Way | 9 | **148** | 144 | **35 s** | 50 s |
| Milky Way, Canon 5D Mark III | 11 | **171** | 158 | 24 s | **23 s** |

- Finishing the picture takes 10 to 15 s of our time.
- Milky Way: star width in the centre is 3.29 px for astro-pipe and 3.14 px for Sequator.
- **The settings for landscapes were tuned on these photos**, so they are no independent test.
- The stacker changed after this test (sharper stars, less noise at the horizon, faster finishing). These scenes were not measured again.

Data: the example photos of nightscapeimages.com.au (tree, farm machine) and photographingspace.com (Milky Way). The photos are not part of this repository.

## Synthetic photos, fixed camera, 2048x1536

These tables are from the first version of the stacker. Later changes are in [docs/stacking.md](../docs/stacking.md#what-we-tested).

Satellites, hot pixels, sky gradient. S/N is green / all colours.

| | 40 frames: S/N | Width centre / corner | Time | 12 frames: S/N | Width centre / corner | Time |
|---|---|---|---|---|---|---|
| **astro-pipe** | **28 / 35** | **2.14 / 2.12** | **13 s** | **16 / 19** | 2.13 / 2.19 | 6 s |
| Siril | 27 / 35 | 2.16 / 2.15 | 24 s | 15 / 19 | 2.17 / 2.20 | 6 s |
| Siril, drizzle | 28 / 35 | 2.17 / 2.15 | 27 s | 15 / 19 | 2.12 / 2.16 | 7 s |
| DeepSkyStacker | 24 / 29 | 2.28 / 2.44 | 33 s | 15 / 18 | 2.20 / 2.40 | 10 s |
| ASTAP | 15 / 18 | 3.05 / 3.34 | 60 s | 15 / 18 | 2.61 / 2.72 | 17 s |
| Sequator, select best pixels | 16 / 19 | 2.75 / 3.19 | 15 s | 14 / 16 | 2.26 / 2.45 | **4 s** |
| Sequator, also lens correction (complex) | 24 / 29 | 2.26 / 2.25 | 27 s | 14 / 17 | 2.19 / 2.31 | 9 s |

## Landscape, 40 synthetic photos, 1024x768

RMS error against the exact picture in sensor steps of one photo, by distance from the horizon.

"With stars" also counts the pixels of all stars that are not saturated.

| | Sky | 8-24 px | 4-8 px | 1-4 px | Ground | With stars: 8-24 px | 4-8 px | 1-4 px |
|---|---|---|---|---|---|---|---|---|
| **astro-pipe**, automatic mask | 1.79 | 1.35 | 0.99 | 1.79 | **0.86** | **1.57** | **1.57** | 2.28 |
| **astro-pipe**, automatic mask, "Soft" | **1.60** | 1.24 | **0.97** | 1.77 | **0.86** | 1.66 | 1.67 | **2.26** |
| Sequator, freeze ground, true mask | 1.83 | **1.21** | 1.24 | **1.64** | 1.21 | 2.62 | 2.13 | 6.68 |

An earlier version of this table compared our picture with the horizon of another photo, which is 0.9 pixels away. It showed 6.85 for our 1-4 px ring. `landscape.py` now uses the true horizon of each picture.

## Satellites: 60 % of the photos have one

Difference between the stacks with and without satellites. "Area" is the part of the sky with more than 3 times the noise; "worst" is the level in noise units that 0.1 % of the sky exceeds.

| | 12 frames: area | worst | 40 frames: area | worst |
|---|---|---|---|---|
| **astro-pipe** | **0.000 %** | **0.7** | 0.000 % | 1.6 * |
| Siril | 0.045 % | 2.7 * | 0.000 % | 1.1 * |
| Siril, drizzle | 0.000 % | 1.2 | 0.000 % | 0.6 |
| DeepSkyStacker | 0.011 % | 1.1 | 0.000 % | 1.0 |
| ASTAP | 0.015 % | 1.0 | 0.009 % | 2.4 * |
| sequator-like emulation | 0.026 % | 2.0 | 0.000 % | 0.6 |

`sequator-like` is our emulation from the public manual (`competitors/sequator_like.py`), not the program. Sequator itself was not part of this test.

\* The program took another base photo for the second stack. One stack was then resampled, which adds noise to the difference.

## Limits

- Four real sessions: one from a small telescope, three with a wide lens on a tripod. No real phone session yet.
- The generator of the synthetic photos belongs to this project.
- Sequator ran under Wine, not under Windows.
- We changed the mixing at the horizon and the sharpening after the first comparison with Sequator. Two other synthetic scenes confirmed that the change at the horizon helps.
- An experienced user can find better settings for each program.

## Repeat

```sh
D=/tmp/bench
cargo run --release -p astro-synth --example write_frames -- $D/lights 40 2048 1536 3500
bench/competitors.sh install                       # Ubuntu 24.04, root; builds Siril and DeepSkyStacker
bench/competitors.sh run $D/lights $D/out
cargo run --release -p astro-pipe -- $D/lights -o $D/out/astro-pipe
python3 bench/compare.py siril=$D/out/siril.fits astro-pipe=$D/out/astro-pipe.fits

# Satellites: stack both folders with the same program
cargo run --release -p astro-synth --example write_frames -- $D/busy 12 1600 1200 2800 busy
cargo run --release -p astro-synth --example write_frames -- $D/clean 12 1600 1200 2800 busy clean
python3 bench/residue.py siril=$D/busy.fits,$D/clean.fits

# Landscape
cargo run --release -p astro-lab --example land -- $D/land
# Stack $D/land/frames with Sequator: "Freeze ground", base image frame0020.dng, sky region painted
python3 bench/sequator_fits.py $D/land/frames/frame0020.dng sequator.tif sequator.fits
python3 bench/landscape.py $D/land sequator=sequator.fits
```

The scripts need numpy, scipy, astropy, tifffile and astroalign.
