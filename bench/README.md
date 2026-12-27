# Comparison with other stacking programs

Date: 2026-12-27. Machine: 4 cores, no other load. Programs ran without a window and with the best settings that we found (`competitors/`). None of them got dark or flat photos.

**Sequator was not tested.** It is closed source, runs only on Windows, and its official download was not reachable from the test machine. `sequator-like` is our own emulation from the public manual (`competitors/sequator_like.py`). It shows the method, not the program.

## What the numbers say

- **Sky, good photos:** astro-pipe and Siril reach the same depth. Our stars are 7 % narrower with 40 frames, and 18 % wider with 12 frames, where we choose less noise.
- **Sky, real night with clouds:** we are 17 to 19 % better than Siril because the app finds the cloudy photos by itself. **With the same 37 photos Siril is equal** (last rows of the M13 table). An expert who removes the bad photos by hand gets the same result.
- **Landscape:** half the error in the 4 to 8 pixels next to the horizon and 31 % less error in the ground than the emulation, although the emulation got a perfect mask by hand. The sky noise of single pixels is 11 % higher, because the stars are sharper.
- **Satellites:** all programs remove nearly everything, also with 12 frames. Our residue is the lowest with 12 frames.
- **Time:** equal to Siril for 40 frames, slower for 12, faster for the 55 M13 frames. Our times include the edited picture.

## Real photos: M13, 55 x 30 s, Seestar S50 Pro, 2160x3840

| | Star S/N, green | Star S/N, all colours | Star width centre / corner | Time |
|---|---|---|---|---|
| **astro-pipe** (left out 18 photos: clouds) | **165** | **202** | **3.90 / 3.54** | **37 s** |
| Siril 1.4.6 | 141 | 170 | 3.96 / 3.63 | 79 s |
| Siril 1.4.6, drizzle | 138 | 170 | 4.04 / 3.64 | 95 s |
| ASTAP (left out 7) | 124 | 157 | 4.12 / 3.95 | 79 s |
| DeepSkyStacker 6.3.0 | 78 | 98 | 4.10 / 3.84 | 96 s |
| sequator-like emulation | 50 | 68 | 3.98 / 3.91 | 122 s |
| *Siril, only the 37 photos that astro-pipe chose* | 166 | 200 | 3.94 / 3.69 | 54 s |
| *Siril drizzle, the same 37 photos* | 157 | 193 | 3.97 / 3.66 | 71 s |

Data: COSMO — cosmo-astro.com, CC BY-NC 4.0. The photos are not part of this repository.

## Synthetic photos, fixed camera, 2048x1536

Satellites, hot pixels, sky gradient. S/N is green / all colours.

| | 40 frames: S/N | Width centre / corner | Time | 12 frames: S/N | Width centre / corner | Time |
|---|---|---|---|---|---|---|
| **astro-pipe** | 28 / 34 | 2.01 / 2.00 | 22 s | **17 / 20** | 2.55 / 2.58 | 13 s |
| Siril | 27 / 35 | 2.16 / 2.15 | 24 s | 15 / 19 | 2.17 / 2.20 | 6 s |
| Siril, drizzle | 28 / 35 | 2.17 / 2.15 | 27 s | 15 / 19 | 2.12 / 2.16 | 7 s |
| DeepSkyStacker | 24 / 29 | 2.28 / 2.44 | 33 s | 15 / 18 | 2.20 / 2.40 | 10 s |
| ASTAP | 15 / 18 | 3.05 / 3.34 | 60 s | 15 / 18 | 2.61 / 2.72 | 17 s |
| sequator-like emulation | 26 / 32 | 2.04 / 2.04 | 42 s | 15 / 17 | 2.02 / 2.10 | 12 s |

## Landscape, 40 synthetic photos, 1024x768

RMS error against the exact picture in sensor steps of one photo, by distance from the horizon.

| | Sky | 8-24 px | 4-8 px | 1-4 px | Ground |
|---|---|---|---|---|---|
| **astro-pipe**, automatic mask | 1.98 | 1.53 | **1.23** | **6.85** | **0.86** |
| sequator-like, perfect mask | **1.78** | **1.35** | 2.77 | 7.52 | 1.24 |
| sequator-like, perfect mask, narrow blend | 1.78 | 1.55 | 3.79 | 9.13 | 1.24 |
| sequator-like, no mask | 1.78 | 1.70 | 4.26 | 13.91 | 1.46 |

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

\* The program took another base photo for the second stack. One stack was then resampled, which adds noise to the difference.

## Limits

- One real session, from a small telescope. No real session with a landscape and no real phone session yet.
- The generator of the synthetic photos belongs to this project.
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
python3 bench/competitors/sequator_like.py $D/land/frames $D/land/frozen --mask $D/land/sky.pgm
python3 bench/landscape.py $D/land frozen=$D/land/frozen.fits
```

The scripts need numpy, scipy, astropy and astroalign.
