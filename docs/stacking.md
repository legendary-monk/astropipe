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
| Lens shading | What is round about the picture centre can be the lens or a nebula. The app follows the sky through the photos: shading stays with the sensor, a nebula moves with the stars. See [below](#lens-shading-or-nebula) | Own |
| Resample | Each RAW sample goes to the 3x3 nearest output pixels with a quadratic B-spline. No debayer step. Fewer than 8 photos: a wider 5x5 kernel | Bayer drizzle; kernel regression (Wronski 2019) |
| Reject | Two passes. Centre: mean without the two brightest samples. Limit: 5 sigma of the **known** sensor noise, plus a tolerance on star slopes and on the error of the centre | Variance-based clipping |
| Sharpen | Two rounds remove the known blur of the kernel, only where the light is clearly above its noise. The change can never make a new peak or dip. The empty sky stays as it is | Iterative back-projection; flux-corrected transport (Boris & Book 1973, Zalesak 1979); local gain from known noise (Lee 1980) |
| Landscape | Sky mask by graph cut from colour, texture and movement of the whole session; ground stacked in tripod coordinates. Empty sky near the horizon uses both stacks, each with the weight of its known noise | Boykov & Jolly 2001; cut by push-relabel, Goldberg & Tarjan 1988 |
| Star trails | Maximum along the true path of the sky, so gaps close; ground from the ground stack | Own |

Memory does not depend on the number of photos. It is 36 bytes for each output pixel, plus 12 bytes for each **sensor** pixel with a landscape. Star trails need 18 bytes for each sensor pixel. `Job.bytes` is the sum. A 12-megapixel photo needs about 0.43 GB, and 1.7 GB at double size.

## Settings for exact control

| Setting | What it does |
|---|---|
| `base` | The photo that sets the picture geometry (camera direction, lens shift). Brightness and noise still come from the automatic choice, so a hazy base photo does no harm. If the base photo cannot be used, the automatic photo replaces it and `plan.base_fault` gives the reason. No effect on star trails |
| `limits: [low, high]` | The exact limits in sigma, not equal on the two sides. They replace the limit from `rejection` in the sky and in the ground. The noise is still the known sensor noise. Satellite masks still follow `rejection`: off means no masks. The smallest limit is 1. No effect on the maximum of star trails |
| `size` | `half`: exact 2x2 average of areas, for noisy or heavily oversampled photos. `double`: a true 2x drizzle with drops of 0.7 sensor pixels (1.0 with fewer than 8 photos). The ground has no movement between photos, so at double size it is interpolated and shows no new detail. Star trails do not have a double size: the maximum of a trail has no finer detail |

With 60 photos, a limit of 2 sigma on one side keeps 98.0 to 98.4 % of the samples (theory for normal noise: 97.7 %). Limits of 1.5 and 3 sigma keep 93.3 to 94.8 % (theory 93.2 %). With 12 photos the centre is less certain and the limits act about 0.2 sigma too wide.

`core/src/raster.rs` is the only place that converts between output pixels and sensor pixels.

## Real photos

Star signal against noise in green, and the time, against Sequator 1.6.2. The full table and its limits: [bench/README.md](../bench/README.md#real-photos-wide-lens-on-a-tripod).

| Scene | astro-pipe | Sequator |
|---|---|---|
| Tree, 10 photos | **185**, **36 s** | 175, 42 s |
| Farm machine, 9 photos | **148**, **35 s** | 144, 50 s |
| Milky Way, 11 photos | **171**, 24 s | 158, **23 s** |
| M13, 55 photos | **166**, **29 s** | 117, 42 s |

Where we are not ahead:

- Milky Way: our stars are 3.29 pixels wide in the centre, those of Sequator 3.14. The step "Sharpen" came later and is not measured on these photos.
- M13: Siril is equal when it gets the same 37 photos. Our lead comes from the automatic choice of photos.
- Finishing takes 10 to 15 seconds of the first three times. It is faster now with synthetic photos, and not measured again on these.
- The settings for landscapes were tuned on the first two scenes. Landscapes have no real phone session.

### Telescope photos

Raw photos of a Celestron Origin (Tom Davenport, CC BY 4.0): [M42](https://doi.org/10.5281/zenodo.25019600), [M13](https://doi.org/10.5281/zenodo.23896480), [M8](https://doi.org/10.5281/zenodo.23896493), [comet C/2025 R2](https://doi.org/10.5281/zenodo.23896491). They showed faults that no synthetic scene had shown:

- **Lens shading or nebula.** The app took the glow of M42 for lens shading and made a dark hole above the core. Corrected, see below.
- **Faint stars** became hard discs with coloured spots, because the noise reduction cut them out with a hard border. The border is soft now. Price: stars of 5 to 20 sigma lose 3 to 9 % of their height.
- **Star map.** The files of this telescope give one axis the wrong direction. The app compares the position with bright stars of the picture and corrects it: 5 of 7 stars fit in M42, 6 of 6 in M13, 7 of 7 in M8.
- Signal against noise is 2 to 13 % better than with Siril 1.4.6 in the same photos. In depth, this version is equal to the one before. Its stars are 9 % narrower where they are small.

## Lens shading or nebula

The app follows places of the sky through up to 40 photos and measures which share of the round shape stays with the sensor.

| Share after two times its error is subtracted | Action |
|---|---|
| At least 0.7, or 0.6 with a wide lens (focal length below 1.5 picture widths) | Correct the shading |
| Lower | No correction |
| Error above 0.15, so the movement is too small to tell | Correct only a wide lens with shading above 20 %, when the sky moved more than 1 % of the width |

The test starts at 20 % of the sky level, and at 4 % with a wide lens. Phones correct most of the shading with a map in the DNG file, but 15 to 25 % can stay. After the stretch, this rest was a bright disc in the middle of the picture.

A wide lens uses the measured rings, because a smooth shape left rings of its own. A telescope uses a smooth shape, which leaves a nebula in the centre.

Shading alone gives 0.81 to 1.03 in synthetic scenes and 0.71 to 1.10 on real phone photos. M42 and M27 give -0.05 to 0.04. Glow above the core of M42 against the right edge, in percent of the sky: -17.2 before, +0.5 after, Siril +0.7.

Real phone photos on a tripod: Shantanu Parmar, [MobilTelesco](https://zenodo.org/records/15846941), CC BY 4.0, 25 photos of 20 or 30 seconds in each session. "Rings" is the largest difference between rings of sky around the centre of the finished picture, in steps of 255. "Uneven" is the part of the sky that is more than 12 steps away from its typical value.

| Session | Rings before | Rings after | Uneven before | Uneven after |
|---|---|---|---|---|
| 4 January | 87 | **3** | 35 % | **0 %** |
| 17 January | 73 | **2** | 41 % | **6 %** |
| 27 February | 54 | **12** | 49 % | **16 %** |
| 3 March, Moon in the picture | 24 | **10** | 30 % | **18 %** |
| 4 March, lamp at the edge | 7 | **5** | 30 % | **18 %** |
| 10 March | 19 | **4** | 2 % | 2 % |
| 16 March, lamp at the edge | **13** | 21 | 24 % | **21 %** |

The stacks of M42 (130 photos) and M13 (45 photos) are the same as before, byte for byte.

Limits:

- The phone photos come from one phone and show no bright Milky Way. The limits 0.04 and 0.6 were chosen with these photos.
- In the session of 16 March, the rings differ more than before, because of the light of a lamp. The next section corrects this.
- With only 5 photos, a disc can stay.
- The linear stack (FITS) keeps a part of the dark corners. The movement cannot separate it from sky glow, and the background removal of the editor takes it away.
- A telescope that follows the sky exactly, without flats, keeps its dark corners. Flats correct this.
- Strong shading together with a large nebula gets no correction. Flats correct this too.

## Light of a town or a lamp

Light from a lamp or a town is steeper than a sky gradient. A part of it stayed as yellow, pink and green patches. It does not move with the stars, so the app can measure it (`Session::glow` in `core/src/vignette.rs`):

1. Subtract the shading and one gradient for all photos. The typical rest is the light that may belong to the camera side.
2. Measure in nine overlapping parts of the picture which share of this rest stays with the sensor.
3. Take nothing below a share of 0.55 and all above 0.85. Parts with a large error follow the other parts.

Each part counts on its own, so the Milky Way in one part stays when a town shines in another. The same seven sessions, "before" is the result of the section above:

| Session | Rings before | Rings after | Uneven before | Uneven after |
|---|---|---|---|---|
| 4 January | 3 | 3 | 0 % | 0 % |
| 17 January | **2** | 3 | 6 % | **0 %** |
| 27 February | 12 | **3** | 16 % | **0 %** |
| 3 March, Moon in the picture | 10 | **4** | 18 % | **8 %** |
| 4 March, lamp at the edge | 5 | **2** | 18 % | **2 %** |
| 10 March | 4 | **2** | 2 % | **0 %** |
| 16 March, lamp at the edge | 21 | **3** | 21 % | **2 %** |

Synthetic scenes, 25 photos, in sensor units (green channel for the Milky Way, worst channel for the town):

| Scene | Light left at the right edge | Milky Way |
|---|---|---|
| Town | 10.5 at most (34 without this step) | |
| Milky Way | | 10.3 |
| Town and Milky Way | 11.6 at most | 9.6 |
| Town and weak Milky Way | 6.0 at most | 1.75 |

M42 and M13 are the same as before, byte for byte, because the step needs a wide lens (focal length below 1.5 picture widths).

Limits:

- The limits 0.55 and 0.85 were chosen with these seven sessions of one phone. The bright Milky Way was only tested in synthetic scenes.
- The halo of the Moon moves with the sky, so it stays.
- A weak rest of the light can stay at the edge next to a lamp.
- Landscapes keep the light above the horizon.

## Few sensor steps between the dark sky and black

A phone records a dark sky as few whole numbers. In 10 bit files, the noise is often only about one sensor step. Three rules did not work there, so stacks without flats kept a dark centre, a bright ring and coloured patches:

1. **Noise.** The app takes the noise from the median distance to the typical value. This distance is a whole number too, so a noise of 0.8 steps was measured as 0.3 or 1.5. Each number now counts as spread evenly over its step (`whole_spread` in `core/src/analyse.rs`). When nearly all values are one of two numbers, their variance gives the noise. This applies below 5 steps of noise.
2. **Rounded photos.** With little noise, the average of many photos stays near the closest whole number. Such photos did not get the shading rule for wide lenses, nor the step for the light of a town. They get both now. The rounding error is subtracted before the light of the town is measured, because it stays with the sensor too.
3. **Dark sky.** The model "the lens multiplies the sky" needs a sky clearly above black. Between 6 and 10 times the noise, the app now uses it only when it leaves less than 0.8 of the error of a plain sum.

The first 13 photos of eight phone sessions, without flats. "Coarser" means that the RAW values were divided and rounded again before the stack, to copy a phone with fewer sensor steps. The numbers are the share of the finished picture that is more than 12 of 255 steps away from the typical sky:

| Session | 1.5 times coarser, before | After | 3 times coarser, before | After |
|---|---|---|---|---|
| 4 January | 0.1 % | 0.0 % | 0.0 % | 0.0 % |
| 15 January | 1.5 % | **0.5 %** | 4.3 % | **0.0 %** |
| 17 January | 5.1 % | **0.0 %** | 0.0 % | 0.0 % |
| 22 January | 9.9 % | **0.2 %** | 0.6 % | **0.0 %** |
| 27 February | 9.0 % | **0.3 %** | 40.2 % | **0.1 %** |
| 4 March, lamp at the edge | 21.9 % | **9.1 %** | 10.0 % | **1.4 %** |
| 10 March | 3.5 % | **0.0 %** | 0.4 % | **0.0 %** |
| 16 March, lamp at the edge | 35.7 % | **9.4 %** | 34.6 % | **1.1 %** |

The original files of this phone, 25 photos: six sessions change by less than 1 %. The four sessions with a lamp, the Moon or cloud become slightly worse: 4 March 1.1 to 2.7 %, 16 March 2.1 to 3.8 %, 17 March 7.6 to 9.7 %, 3 March 7.5 to 11.2 %. In the last one, a pink patch below the Moon is stronger. Stars have the same length. M42 and M13 are the same as before, byte for byte.

This price comes mostly from the stretch and not from the sky background. The default look stretches by the noise, and the noise is now measured lower (red 1.2 instead of 1.7 steps). The picture gets more contrast, so old uneven light is easier to see. In the linear stacks, the uneven light is nearly equal (3 March 0.64 steps in both versions). Four simple rules against this price were tested, and none kept the gain on coarser files.

Limits:

- All photos come from one phone, and the coarser values are a copy of the effect, not another phone.
- **A weak Milky Way through the centre of the picture loses about half of its light** (a band with 5 % of the sky brightness, added to real photos: 46 to 47 % stays in one run of photos, 23 to 29 % with an hour between the photos). This was so before this change too. Bands of 25 % and more mostly stay in a session of up to 25 minutes (82 to 113 %), but then the disc of the lens stays as well. Flats correct this.

## Haze around the Milky Way

A smooth surface cannot tell a ring of the lens from the Milky Way, so the light pollution removal of the editor is stiff, and patches stay. The star map knows where the Milky Way is. With it, the editor measures the haze more closely (`core/src/even.rs`):

1. Measure the level of the sky between the stars in 64 x 48 cells.
2. Fit three things at the same time: rings around the middle of the lens, a smooth surface, and the typical light of the Milky Way. The Milky Way is white to yellow. Any other colour with its shape is haze.
3. Follow what is left closely where the sky is dark. Inside the Milky Way, correct only colours that it does not have, because clouds of stars and dark lanes are real.
4. Subtract all but the light of the Milky Way.

The rule only subtracts smooth light. It draws no Milky Way: only light that the photos recorded stays. It runs for fields of 30 degrees and more without a landscape, when at least 30 % of the picture is outside of the Milky Way. With less dark sky, the editor says so.

Eight phone sessions, 25 photos each, with values three times coarser than in the files of the phone. Uneven sky more than 20 degrees from the Milky Way, in steps of the finished JPEG (0 to 255):

| Session | Before | After | Coloured, before | Coloured, after |
|---|---|---|---|---|
| 4 January | 11 | **10** | 2 | **1** |
| 15 January | 8 | 8 | 2 | **1** |
| 17 January | 13 | **11** | 3 | **2** |
| 22 January | 17 | **9** | 11 | **2** |
| 27 February | 23 | **16** | 4 | **1** |
| 4 March, lamp at the edge | 47 | **17** | 16 | **5** |
| 10 March | 9 | **8** | 2 | **1** |
| 16 March, lamp at the edge | 27 | **11** | 5 | **2** |

These photos show no bright Milky Way. So one was added to four of the stacks, with 3 % and with 10 % of the sky light and with a shape that differs from the one in the rule. Before, 12 to 64 % of its light stayed. Now 87 to 111 % stay. M42, M8 and M13 are the same as before, byte for byte.

Limits:

- Yellow town light exactly over the Milky Way keeps a part of its colour: 32 to 45 % in tests with real photos and an added Milky Way. Without this, the Milky Way itself becomes grey.
- Haze that lies over the Milky Way and has its shape cannot be told apart from it. In a synthetic scene without a Milky Way, 17 % of the haze strength stayed in its place.
- Weak wide light outside of the Milky Way goes away too, such as the zodiacal light or large faint nebulae. The Magellanic Clouds, Andromeda and the nebulae of the star map are protected when they are larger than one degree.
- No real session with a bright Milky Way was tested in full quality, only a screenshot of one.

## Corner stars of a phone

The lens of a phone bends the picture in waves: from the middle to the corner the scale falls, rises and falls again. A model with two distortion terms follows the inner part, where most stars are, and misses the corners by many pixels. Corner stars became lines.

A wide lens (focal length below 1.5 picture widths) now gets five terms, but only when they lower the misfit by more than 10 %. With little movement or a simple lens, the model keeps two terms.

Median length of the stars in the outer quarter of the picture, 25 photos per session, same phone photos as above. The stars of one photo have a length too, because the sky moves during the exposure.

| Session | Before | After | Stars found before | Stars found after |
|---|---|---|---|---|
| 15 January 2024 | 8.8 px | **5.1 px** | 181 | **494** |
| 17 January | 8.5 px | **5.4 px** | 62 | **138** |
| 22 January | 6.5 px | **5.7 px** | 236 | **375** |

A second measure with other detection limits, in nine sessions, gives stars that are at most 0.45 px longer than in one photo (before: up to 8.6 px).

The movement of the stars shows the lens only where many stars pass, so the last corners stayed uncertain. The angle of the corner was 38.8 to 41.4 degrees in ten sessions of the same phone. Now the app also finds the photo on the sky and fits the lens with the known places of the stars, with six terms, from the middle outwards (`core/src/lens.rs`). It keeps the old lens when it does not recognise the sky or when the misfit grows by more than 5 %. The angle is now 39.2 to 39.4 degrees in all ten sessions.

| Session, 25 photos | Spread of one place of the sky beyond 0.9 of the corner distance, before | After |
|---|---|---|
| 17 January | 38 px | **0.8 px** |
| 18 January | 22 px | **0.4 px** |
| 10 March | 5.6 px | **0.6 px** |
| The seven others | 1.4 to 2.8 px | **0.3 to 1.0 px** |

The stack of 17 January has 206 stars in the outer quarter instead of 136. In the other sessions the typical star length changes by less than 0.1 px. The time is the same. Lenses longer than 1.5 picture widths do not use this step.

Limits: one phone model. No real session with a landscape was tested.

## Cloud over a part of the picture

In the session of 17 March, cloud hid the stars on one side. Two faults followed:

- **Cut to a strip.** The app measures cloud with the stars. Where it sees none, the fitted surface is free, and one edge got more than 100 times the weight of the rest. The stack was cut to 352 x 1168 pixels. The factor now has the limits 1/e and e, and the stack has 3984 x 3016 pixels.
- **Red disc in the centre.** The test for lens shading scaled the sky light by the measured cloud. But cloud dims the stars, and the sky stays about as bright (it changed by less than 20 %). The test then saw no shading (share -0.07) and corrected nothing. Without the cloud factor the share is 0.77.

Weak coloured patches stay at the top edge of this picture, because the cloud itself has light (8 % of the sky is uneven). Seven other sessions did not get worse.

## What we tested

Depth is the total light of the faintest star that a perfect detector finds at 5 sigma. **Lower is better.** Scenes are synthetic with known truth: `cargo run --release -p astro-lab --example score`.

| Scene | New: depth | Star width | Old stacker, two modes: depth |
|---|---|---|---|
| Phone, 60 photos | **31.5** | 1.94 | 37.8 / 35.6 |
| 12 photos, many satellites | **78.8** | 1.96 | 92.3 / 80.3 |
| Faint satellites, 60 | **31.6** | 1.94 | 37.8 / 35.7 |
| Moving cloud, 60 | **36.3** | 1.97 | 47.8 / 44.4 |
| Landscape, 60 | **31.9** | 1.94 | 38.6 / 36.3 |
| Tracked telescope, 40 | 61.0 | 2.78 | 66.1 / **60.4** (width 3.36) |

The old column was measured before the depth score used only stars near the limit, so compare only large differences.

### Star width

Before and after the new step "Sharpen", with two sets of seeds (`score` alone, and `score 1`). "Exact" is the same score on the true scene, so it is the best possible width.

| Scene | Exact | Before | After | Pixel noise | Total error |
|---|---|---|---|---|---|
| Phone, 60 | 1.89 | 2.10 / 2.08 | **1.94 / 1.92** | -12 / -13 % | -20 / -19 % |
| Moving cloud, 60 | 1.89 | 2.13 / 2.02 | **1.97 / 1.85** | -11 / -11 % | -17 / -9 % |
| Sharp lens, 40 | 1.19 | 1.53 / 1.50 | **1.36 / 1.34** | -12 / -12 % | -26 / -26 % |
| 12 photos | 1.89 | 2.07 / 2.06 | **1.96 / 1.94** | -12 / -13 % | -13 / -11 % |
| 5 photos | 1.89 | 2.51 / 2.46 | **2.06 / 2.00** | 0 / 0 % | -5 / -11 % |
| Milky Way, wide lens, 11 | 2.60 | 2.72 / 2.77 | **2.70 / 2.71** | -12 / -12 % | -11 / -12 % |
| Tracked, 40 | 3.06 | 2.88 / 3.10 | 2.78 / 3.02 | -13 / -13 % | **+2** / -6 % |
| Telescope, 30, stars 4 px wide | 4.00 | 4.11 / 4.07 | 4.11 / 4.10 | -13 / -13 % | -10 / -11 % |

- The depth is the same within 1 % where the scene has stars near the limit. On the phone, cloud and sharp-lens scenes the score looks 6 to 11 % better. Their faintest stars are far above the limit, so this shows sharper stars and not more depth.
- The noise is lower because the old step also sharpened the grain of the empty sky.
- Dark rings: the mean light around bright stars is 0.00 to -0.13 parts of the pixel noise, the same as without the step.
- Tracked scene: `soft` has an error of 1.57 against 1.88 with one set of seeds, and the same error with the other set. Some stars become narrower than the true ones there. For photos with wide stars `soft` is a good choice.
- A paper on telescope data found that a kernel makes well-sampled stars wider. Here the kernel adds 3 % at a star width of 4 px, so it is no problem.

### Size

| Scene | Half: width, depth | Full | Double |
|---|---|---|---|
| Sharp lens, 40 (exact 1.19) | 1.81, 38.7 | 1.36, **27.4** | **1.26**, 28.9 |
| Phone, 60 (exact 1.89) | 2.44, 39.1 | 1.94, **31.5** | 1.93, 33.8 |
| 12 photos (exact 1.89) | 2.34, 88.6 | 1.96, 78.8 | 1.95, 79.0 |

Double size gives finer stars only when the stars are smaller than about 1.5 pixels. It always needs four times the memory and time. The claimed noise agrees with the measured noise: 1.03 (half), 1.01 (full), 0.98 (double).

### Horizon

`bench/landscape.py`, noise of star-free sky pixels against the distance from the horizon. The other seeds are the check: the method was developed on seed 46.

| Distance | Before, seed 46 | After, seed 46 | Sequator, seed 46 | Before / after, seeds 101, 202, 303 |
|---|---|---|---|---|
| 8 to 24 px | 1.35 | **0.96** | 1.21 | 1.24 / 1.00, 1.21 / 0.96, 1.24 / 0.98 |
| 1 to 4 px | 1.78 | 1.77 | **1.64** | not better |
| All sky | 1.79 | **1.54** | 1.83 | |

Faint stars in this zone lose 1 to 2 % of their light, bright stars none. There is no step in the noise (1.01, 1.15, 1.35, 1.52 with growing distance). The last 4 pixels at the edge stay 8 % worse than Sequator.

### Speed

12 photos of 3 megapixels: 3.8 s before, 2.8 s after. 40 photos: 9.6 s before, 7.4 s after. 4 runs each, in turn with the other version, on a shared computer. The camera fit starts from the last solution, and the sky mesh is interpolated by rows.

### Tested and not used

| Idea | Result |
|---|---|
| Double size as the default | No gain in depth, see above. Four times the memory |
| Double size with drops of 1.0, or of 0.5 to 0.6 | 1.0 is not sharper than full size. Smaller drops have more noise |
| Narrower kernel at full size | 1 to 5 % narrower stars, 11 to 50 % more grain, no gain in depth |
| Three or more rounds of sharpening | No gain |
| Sharpen the empty sky too | Only more grain |
| Small kernel for fewer than 8 photos | Stars 2 % narrower than with the wide kernel and sharpening, but 38 % more grain and a larger error |
| At the horizon: weights only from the noise | Lowest error, but faint stars lose 4 % of their light |
| At the ground edge: tighter rejection, monotone interpolation, bilinear debayer | No gain in the last 4 pixels. Bilinear is worse: 2.45 against 1.77 |
| Adaptive noise filter in the stack | Hurts faint stars |
| Debayer first, then stack | Colour leaks between neighbours: red to green ratio of small stars wrong by 58 to 66 %. Ours: 1 % |
| Rejection with noise measured from the samples | With 5 to 8 photos and 10 to 30 % outliers, 4.8 to 12.6 times the error of the ideal stack. Known noise: 1.01 times or less |
| Neural networks | They add learned content. The app promises that nothing is invented |

## Comet stack

The comet moves against the stars, so one stack cannot show both. The user marks the comet in two photos.

1. The marks become directions on the sky. The comet goes along a great circle with a constant speed, by the middle of each exposure. Without usable capture times, the order of the photos takes their place, and the program says so.
2. The normal stack is made first. Each photo also gives a small part around the expected place of the comet.
3. A matched filter over all these parts together corrects both ends of the way. The marks count as a measurement with an error of 4 pixels. Below 6 sigma the marks stay as they are.
4. The second stack turns each photo with the comet. The stars come from the first stack and are subtracted from each photo. The centres of bright stars are left out when the way is longer than 40 pixels.
5. With sharp stars: around the comet, the picture is the comet stack plus the stars of the first stack. Far away, it is the first stack without any change.

All numbers are from synthetic scenes of 0.8 megapixels. **No real comet session was tested.**

| Star light left in the comet stack, way 80 px, 30 photos | faint stars (90 to 300) | 300 to 1000 | 1000 to 5000 | above 5000 |
|---|---|---|---|---|
| Rejection only | 111 % | 89 % | 44 % | 6 % |
| With subtraction | 10 % | 4 % | 4 % | 0.2 % |

The level on the line of a star is at most 0.4 sigma above the sky beside it. With rejection only and a way of 15 pixels it was 28 sigma. This is why there are always two stacks.

Marks with an error of 3 pixels on each axis (median 4.6 pixels), ten scenes for each line. Error of the comet after the correction:

| Scene | median | worst | corrected |
|---|---|---|---|
| Bright comet, way 60 px | 0.7 px | 0.8 px | 10 of 10 |
| Phone, way 40 px | 1.0 px | 1.4 px | 10 of 10 |
| Weak comet, way 60 px | 1.9 px | 3.2 px | 10 of 10, 3 of them more than 2 px wrong |
| Way 20 px | 1.3 px | 5.5 px | 8 of 10 |
| 10 photos, way 30 px | 1.8 px | 5.4 px | 8 of 10, 1 of them more than 2 px wrong |
| Very weak comet, way 60 px | 4.9 px | 6.7 px | 0 of 10, the marks stay |

Limits:

- A way below 4 pixels gives an error. Below about 30 pixels, stars that touch the head stay as short lines.
- Nebulae behind the comet become blurred along the way, everywhere in a stack of the comet alone.
- The speed must be constant. Star trails cannot follow a comet.
- Each photo is read four times instead of two, so the stack takes about twice as long. The memory for stacking does not change.

## Aligned photos

Each photo becomes one file with the same position, brightness and look, for a time-lapse. One photo is in memory at a time. The curve comes from the session and not from the photo, so nothing flickers. On 12 synthetic photos with two different exposure times: stars within 0.07 pixels on each axis, star light from 0.95 to 1.03, sky from 0.998 to 1.001 of the mean. With a still ground, the photos keep the small jumps of a lens stabiliser. Satellites stay, because each file is one photo. Parts outside of a moved photo are black.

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
- No mosaic.
- Double size needs a lot of memory: a phone browser cannot hold it for a 12-megapixel photo.
- The results in "Star width", "Size" and "Horizon" are from synthetic photos only. They are not confirmed on real photos.
- HEIC does not open.
- JPEG photos work but have no true sensor noise model, so rejection is less exact. Hot pixels are removed from the sky, but stay in the landscape, where they look like lamps.
