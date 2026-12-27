# How the stacker works, and why

The literature study is in [research/algorithms.md](research/algorithms.md). Most papers were read as abstracts or source code, not in full. This page lists what we tested, what we chose, and the measured reason. Comparison with other programs: [bench/README.md](../bench/README.md).

## Pipeline

| Step | Method | Origin |
|---|---|---|
| Measure each photo | Stars, sky level, noise per colour (photon transfer: read noise and gain) | Sensor calibration practice |
| Find satellites | Line search in the photo minus stars (Radon transform), then a test: a real line moves against the stars and does not repeat at one place | Nir, Zackay & Ofek 2018 |
| Align | One camera model with lens distortion for all photos, a rotation and a small lens shift for each photo | Bundle adjustment |
| Weigh | Signal against noise, star width, cloud. Photos with more than 3 times light loss are left out | Optimal coaddition |
| Match the sky | Smooth brightness surface per photo, cloud veil from star brightness | LSST-style background matching |
| Resample | Each RAW sample goes to the 3x3 nearest output pixels with a quadratic B-spline. No debayer step. Fewer than 8 photos: a wider 5x5 kernel | Bayer drizzle; kernel regression (Wronski 2019) |
| Reject | Two passes. Centre: mean without the two brightest samples. Limit: 5 sigma of the **known** sensor noise, plus a tolerance on star slopes | Variance-based clipping |
| Sharpen | One step that removes half of the known blur of the B-spline. The full step gives 6 % narrower stars but 12 % more grain, with the same depth | Iterative back-projection, one round |
| Landscape | Sky mask by graph cut from colour, texture and movement of the whole session; ground stacked in tripod coordinates; blended at the horizon | Boykov & Jolly 2001; cut by push-relabel, Goldberg & Tarjan 1988 |
| Star trails | Maximum along the true path of the sky, so gaps close; ground from the ground stack | Own |

Memory does not depend on the number of photos: 36 bytes per pixel, or 48 with a landscape.

## What we tested

Depth is the total light of the faintest star that a perfect detector finds at 5 sigma. **Lower is better.** Scenes are synthetic with known truth: `cargo run --release -p astro-lab --example score`.

| Scene | New: depth | Star width | Old stacker, two modes: depth |
|---|---|---|---|
| Phone, 60 photos | **34.0** | 2.10 | 37.8 / 35.6 |
| 12 photos, many satellites | **77.1** | 2.07 | 92.3 / 80.3 |
| Faint satellites, 60 | **34.2** | 2.10 | 37.8 / 35.7 |
| Moving cloud, 60 | **39.1** | 2.13 | 47.8 / 44.4 |
| Tracked telescope, 40 | 60.6 | 2.88 | 66.1 / **60.4** (width 3.36) |
| Landscape, 60 | **34.4** | 2.10 | 38.6 / 36.3 |

Tested and not used:

| Idea | Result |
|---|---|
| Drizzle on a 2x finer grid | No gain in depth (34.3 to 36.2 against 34.2). Four times the memory |
| More than one round of back-projection | No gain, more noise |
| Adaptive noise filter in the stack | Hurts faint stars |
| Debayer first, then stack | Colour leaks between neighbours: red to green ratio of small stars wrong by 58 to 66 %. Ours: 1 % |
| Rejection with noise measured from the samples | With 5 to 8 photos and 10 to 30 % outliers, 4.8 to 12.6 times the error of the ideal stack. Known noise: 1.01 times or less |
| Neural networks | They add learned content. The app promises that nothing is invented |

## Landscape mask

Overlap with the true mask (IoU) in the experiments: 0.96 to 0.99 for hills, forest, a tower, lit ground and a town. It fails when the ground is as bright as the sky and has no texture. The user then paints a short line on the wrong part, and the graph cut uses the line as a fixed fact.

## Bugs that only better tests showed

- **Real photos:** the map of sensor offsets took the glow around M13 for an offset and made a dark hole. It now uses wide structures only for phone photos with smoothed RAW data.
- **Exact geometry:** the sky was up to 0.3 pixels away from the ground, because the lens shift of the reference photo was lost.
- **Stars at the horizon:** a safety distance of 3.8 pixels removed a bright star that 30 photos showed clearly. It is now 0.3 star widths and half a mask cell, and the stacks mix over a wider band.
- **Speed:** the search for a landscape took 8 of 11 seconds for 12 photos of pure sky. The new solver finds the same cut 9 times faster.

## Limits

- The camera must stay on one tripod position for a sharp landscape. Panning star trackers move the ground.
- Clouds: photos are left out or weighted, holes in the cloud are not used.
- No mosaic and no 2x output.
- HEIC does not open.
- JPEG photos work but have no true sensor noise model, so rejection is less exact. Hot pixels are removed from the sky, but stay in the landscape, where they look like lamps.
