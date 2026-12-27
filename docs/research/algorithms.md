# Algorithms for combining many noisy RAW exposures

Research note, December 2026. Main use: tripod, no tracking, wide field, 10-300 Bayer frames. Second use: tracked deep sky.

## 0. How to read this
Every claim has a tag. The tag says what was opened, not how much the claim is believed.

| Tag | Meaning |
|---|---|
| [A] | Verified: abstract opened (through Consensus). The full text was not read |
| [C] | Verified: source code, licence file or technical note opened on GitHub |
| [L] | Measured for this note with a small simulation. Setup in section 8 |
| [S] | Only a web search summary was seen |
| [M] | From memory. Check before use |

**Not opened:** arXiv, IOP, IPOL, PixInsight, Siril and readthedocs are blocked in this session. So no paper was read in full, and equations tagged [M] need a check against the paper. No PixInsight or Siril page was opened.

Symbols: `y_i` sample of frame i, `s_i` its noise after brightness scaling, `T_i` transparency, `f_i` star FWHM, `N` frames, `k` outliers at one pixel. "Cell" is the state per pixel and channel.

### What the app did before this study (read in `core/src/stack.rs`, `core/src/register.rs`)
- State: mean, spread, weight, 3 x f32 per channel, so 36 bytes per pixel: 432 MB at 12 MP, 864 MB at 24 MP.
- Two passes: `add`, then `prune`. Prune removes a sample when `d^2 > min(0.72 (n-w)/w, 9) * max(spread/n, floor)`.
- Weight: one number per frame, `1/(noise*scale)^2 * min(1, (median f / f)^2)`.
- Sampling: below 60 frames bilinear on each colour lattice (16 taps); from 60 frames nearest sample at 1x ("drizzle").
- Sky: smooth gradient per frame, matched to a common gradient. This is background matching already.

Three weak points follow from this code:

1. **Masking.** `k` equal outliers in `N` samples have `d^2/variance = (N-k)/k`, for any brightness. Prune needs more than 9 (less for small N). So it fails when about 10 % of the samples are bad: k=2 for N <= 20, k=3 for N <= 30 (arithmetic, confirmed in [L]).
2. **A cliff at 60 frames.** Frame 60 changes star width and noise texture at once (section 3).
3. **No spatial context.** Each pixel decides alone, so faint trails and the wings of bright trails stay.

## 1. Optimal coaddition
### 1.1 Direct weighted mean

```
z = sum w_i y_i / sum w_i
w_i = 1/s_i^2                  best average S/N per pixel
w_i = |phi_i|^2 / s_i^2  ~  1/(s_i^2 f_i^2)   for point sources
```
Both weights are given in LSST DMTN-015 [C]. `s_i` includes the factor 1/T_i, so transparency enters squared. SDSS Stripe 82 coadds were weighted by seeing, transparency and background noise (Jiang 2014 [A]). The formula `T/(f^2 s^2)` often quoted for Annis 2014 is [M].
- Cost: 12 B per cell, 1 pass, streaming.
- Weights must not depend on the signal and must vary slowly in space. Otherwise the stack has no defined star shape [C: DMTN-015] [A: Mandelbaum 2023].
- Gain of better weights is small here [L]: with 15 % scatter in FWHM, today's rule reaches 97.3 % of the ideal point-source information, `1/s^2` 95.7 %, `1/(s^2 f^2)` 95.8 % (but stars 3 % sharper). With 30 % scatter: 90.5, 84.7, 85.2 %.

### 1.2 Weight that varies inside the frame
For untracked frames a star moves through dark corners and soft corners. One weight per frame is then wrong. After division by lens transmission `t(x,y)`, with sky noise dominant:

```
var_i(p) = scale_i^2 * (g*sky(p)/t(p) + read^2/t(p)^2)       p = position in the sensor
w_i(p)   = 1 / (var_i(p) * f(p)^2/f0^2)                      f(p): star width map, one for all frames
```
- Cost: no extra cell memory. Evaluate at the 16 px block corners which already exist.
- Exposure time lost today when an output pixel sees `t` uniform in [tmin, 1] [L]: 0.4 % (tmin 0.8), 2.1 % (0.6), 6.5 % (0.4), 10.6 % (0.3). Sharpness gain at the edges was not simulated.
- Failure: a wrong transmission map. The weight only changes noise, not brightness, so errors are harmless.

### 1.3 Proper coadd (Kaiser; Zackay & Ofek 2017)
```
P_i, Y_i = Fourier transforms of star shape and frame;  c_i = 1/s_i^2
Z = sum c_i conj(P_i) Y_i / sqrt( sum c_i |P_i|^2 * sum c_i )
P_Z = sqrt( sum c_i |P_i|^2 / sum c_i )
```
Equation from DMTN-015 [C]; Zackay & Ofek use other flux units.
- Claim: a few to 25 % more survey speed than weighted coadds, for deep ground-based surveys [A: paper I]. The result keeps all information and has white noise when the background dominates [A: paper II].
- Counter-claim: with 200 simulated exposures and 0.7" median seeing, the gain over a well weighted direct coadd was only 0.1 mag [C: DMTN-015].
- Assumptions: white noise, constant PSF in the image, no missing pixels, no edge inside the area. DMTN-015 calls them "simply invalid for any realistic coadd" [C]. Bayer data has 50-75 % missing pixels, and rejection makes more.
- Cost: complex sum per pixel plus `sum c|P|^2` per tile, about 8-10 B per cell, 1 pass, but FFT tiles with overlap per frame.
- Licence: MATLAB code exists [A]; licence not checked.
- **Verdict:** wrong tool for a tripod phone if FWHM hardly changes between frames (an assumption; check on real sessions). Keep for tracked long focal length.

### 1.4 PSF-homogenised coadd
Convolve each frame to one common star shape, then average. It loses S/N against the other methods [A: paper I] [C: DMTN-015]. Useful only as a **comparison image** for outlier detection (section 2.5).

### 1.5 Likelihood image for detection
`Psi = sum c_i (phi_i corr y_i)`, `Phi0 = sum c_i |phi_i|^2`, S/N map `= Psi/sqrt(Phi0)` [C: DMTN-015]. It is optimal for finding stars, not for display. A filtered finished stack is close enough for star masks.

## 2. Robust rejection
### 2.1 Classic estimators which need all samples

All need the full column of N samples: `2N` to `4N` bytes per cell, or tiles with N file reads per tile. At 12 MP and 100 frames, 16-bit Bayer data is 2.4 GB on disk. Tiles work, but every frame must be opened once per tile group.

| Method | Rule | Efficiency / limit |
|---|---|---|
| Median | middle value | Noise 1.25x of the mean at N=100 [L]. Never breaks below 50 % outliers |
| Kappa-sigma | repeat: drop `abs(y-med) > kappa*sd` | Same masking limit as today's rule: about 10 % outliers at kappa 3 [L] |
| Winsorised sigma | replace values beyond `m +- 1.5 sd` by the limit, `sd *= 1.134`, iterate, then clip with that sd [M] | Better sd, still needs all samples |
| Linear-fit clip | sort, fit `y = a + b*rank`, clip on distance from the line [M] | For drifting sky. Needless after gradient matching |
| MAD clip | `sd = 1.4826 * median(abs(y-med))` | Breakdown 50 %; MAD is noisy for N < 15 |
| Percentile | drop outside `med*(1-a), med*(1+b)` [M] | For N < 6 |
| Biweight | `u=(y-M)/(c*MAD)`, c=6, `M + sum (y-M)(1-u^2)^2 / sum (1-u^2)^2` over `abs(u)<1` [C: astropy] | Smooth weights; needs median and MAD first |
| Huber | weight `min(1, delta/abs(r))`, delta about 1.5 sd | Never fully removes a bright trail |
| Auto-adaptive (DeepSkyStacker) | iterate `w = 1/(sd^2 + (y-m)^2)`, `m = sum w y / sum w` [C] | 10-12 % more noise with no outlier present; leaves 5.9x ideal error at N=10, k=2 [L] |
| Generalised ESD | see below | Best control of false alarms; O(k N) |

**Generalised ESD** (Rosner 1983). Remove the most extreme value `j` times, j = 1..kmax:
```
R_j   = max abs(y - mean)/sd   of the remaining n = N-j+1 samples
lam_j = (n-1) t / sqrt((n-2+t^2) n),  t = quantile_{t, n-2 dof}(1 - alpha/(2n))      [M]
number of outliers = largest j with R_j > lam_j       (do not stop at the first failure)
```
It controls false alarms with 1..k outliers, and the critical values are good for up to 10 outliers in samples as small as 25 [A]. Not streaming.

### 2.2 Known noise instead of measured noise
The measured spread contains the outliers. The sensor noise does not.
```
var(v) = read^2 + g * max(v_sensor, 0)                 g, read from DNG NoiseProfile, or fitted from frame pairs
keep if abs(y - c) <= kappa * sqrt(var) * scale + a * abs(c - sky)
```
The second term allows for seeing, scintillation and small alignment errors on stars. SWarp has the same form: `clip_sigma*sigma_eff + clip_ampfrac*abs(mu)`, with Poisson noise in `sigma_eff` and the median as centre [C: `coadd.c`, GPL-3]. Gruen 2014 reports better noise than a median stack and a star shape that stays linear if the frames are moderately alike [A].
- Cost: 0 B, but the centre `c` must be robust. Adding only a noise ceiling to today's rule fails: at N=10 with one 50-sigma outlier the error is 20x ideal, because good samples are removed first [L].
- Failure: stars are clipped when `a` is too small. Even "10 sigma" clipping is unsafe on stars with varying PSF [C: DMTN-015].

### 2.3 Robust centres with constant memory
| Method | State per cell | Passes | Notes |
|---|---|---|---|
| Today | 12 B | 2 | Fails at about 10 % outliers |
| **Seeded winsor mean** (this note) | 12 B | 2, rare third | Below |
| Median of 5 group means | 20-24 B | 2 | Safe for k <= 2 always; k=3 fails in 44-67 % of pixels at N = 10-60 with 50-sigma outliers [L] |
| Hold back the 3 highest | 24 B or more | 2 | Safe for k <= 3; planes, satellites, headlights are all positive [L] |
| P2 (Jain & Chlamtac 1985) | about 30 B for one quantile (5 heights, 5 positions) [M] | 1 | Small fixed storage [A]; heuristic, weak for N < 30 |
| Binned median (histogram in mean +- sd) | 16-32 B for 16 bins | 2-3 | Range must be known first; breaks when sd is inflated [M] |
| t-digest | hundreds of bytes [M] | 1 | Too large per pixel |
| Reservoir of 5 samples | 20 B | 1 | Median of 5 random frames; noise about 0.54 sd [M] |

**Seeded winsor mean.** Idea built for this app; no paper found for this exact form.
```
pass 1, per cell (3 floats a,b,c):
  samples 1..3: store the raw values in a,b,c        (NaN marks "empty")
  at sample 3:  m = median(a,b,c); n = 2; c = marker
  later:        n += 1;  m += clamp(y - m, -2s, 2s) / n          s = known noise + a*signal
pass 2, per cell (m, sum, kept|seen):               kept and seen weight: two u16 fixed-point numbers
  seen += w;  if abs(y - m) <= 3 s sqrt(1 + 1/N):  sum += w (y - m);  kept += w
end:  value = m + sum/kept;  if kept < seen/2: flag the cell    (majority test)
pass 3, only when flagged cells exist: repeat for these cells with the frames in reverse order
```
Failed pixels in percent (error above 1.2 sigma of one frame) [L]:

| N | k | outlier | today | kappa-sigma | median | seeded | seeded + pass 3 |
|---|---|---|---|---|---|---|---|
| 10 | 2 | 10 sigma | 99.4 | 99.4 | 1.6 | 6.7 | 0.1 |
| 15 | 3 | 10 sigma | 99.9 | 99.8 | 0.8 | 8.0 | 0.0 |
| 20 | 3 | 50 sigma | 100 | 100 | 0.1 | 4.5 | 0.0 |
| 30 | 3 | 50 sigma | 54.6 | 0.0 | 0.0 | 1.9 | 0.0 |
| 100 | 4 | 50 sigma | 0.0 | 0.0 | 0.0 | 0.4 | 0.0 |
- With no outliers the noise is 1.01x ideal, and 1.05x if the noise model is 20 % too low [L].
- Visit frames in shuffled order: a satellite train or a plane hits neighbouring frames.
- Lost: the measured variance per pixel. Use the noise model, or measure the variance in 8 px blocks.
- Failure: wrong noise model; variable stars; mostly covered sky (clouds, trees).

### 2.4 Grown masks
A trail has wings below the clip limit. Growing the mask removes them. Desai 2016 (DES) grows from 5 to 2.5 to 1.5 sigma [C: described in DMTN-080]. Gnuastro 0.23 masks diffuse outliers from their contiguity [A]. The IPOL code uses a 5x5 soft minimum [C].
```
E = abs(y - c)/s averaged over 2x2 Bayer cells        (one plane at 1/4 size)
M = E > 4;  repeat 3x: M |= dilate3x3(M) & (E > 1.5);  drop groups smaller than 4 cells
```
Cost: one 1/4-size plane for the current frame, 1 bit per 4 pixels per frame if stored: 0.4 MB per 12 MP frame before run-length coding.

### 2.5 CompareWarp: temporal coherence (AlSayyad 2018)
```
1  static model S = clipped mean (2.5 sigma, 3 rounds) of PSF-matched frames
2  per frame: D = matched frame - S;  regions with abs(D) > t sigma  (t = 5 in the note, 7.5 in the code)
           count[p] += 1 on every region pixel
3  per region: n = mean number of frames;  m = int(min(0.4 n, 2 + 0.03 n))
           artefact if more than 50 % of its pixels have 0 < count <= m
           otherwise it is a persistent residual (bright star, variable star): keep
4  coadd = plain weighted mean without the artefact regions
```
Constants from the LSST code and DMTN-080 [C].
- Claimed on HSC data, 3 tracts, 2 to tens of epochs: cleaner than the older SafeClip and better star photometry than both SafeClip and per-pixel sigma clipping. Stellar locus width in one example: 14.35 mmag against 18.48 mmag for sigma clipping [C].
- Cost here: today's cell (model), a `u8` count at 1/4 size (0.25 B per pixel), and one region mask per frame. 3 passes: model, count, final mean.
- PSF matching is the slow step at LSST [C]. Use 2x2 Bayer binning in its place, which makes FWHM changes small.
- Failure: artefacts that overlap in many frames count as persistent [C]. Background offsets give false alarms [C], but this app matches backgrounds first.
- Licence GPL-3 [C]. Write it new from the description.

### 2.6 Trails by Radon transform (Nir, Zackay & Ofek 2018)
The best detector is correlation with a line widened by the star shape. The fast Radon transform needs O(N^2 log N) operations [M] and reaches the theoretical S/N on simulated images [A].
```
im = (y - c)/s, binned 4x4, stars masked, clipped at +-3
R0[row][0][x] = im[row][x]
level m: for shift d in -(2^m - 1) .. 2^m - 1:   h = trunc(d/2)
         Rm[r][d][x] = R(m-1)[2r][h][x] + R(m-1)[2r+1][h][x + d - h]      (sign as in the code)
S/N = R / sqrt(Radon of the variance image);  run on im and on its transpose
```
Structure from the pyradon code [C, GPL-3].
- Why it matters: a trail at 1 sigma per pixel, 3 px wide and 500 px long has S/N 39 as a line in one frame, but no pixel reaches 3 sigma [L, arithmetic].
- The Hubble version (Stark 2026) finds features well below the noise level, with 85 % recovery and 2.5 % false detections against trails found by eye [A]. It can struggle in dense star fields [C]. Its code is in `acstools`.
- LSST uses Canny edges and a Hough transform, then grows the mask by 5 PSF widths [C].
- Cost: about 1 MP of f32 per frame, 2 x 10^7 additions per direction. Constant memory.
- Failure: any positive background error looks like a line; bright stars must be clipped. Curved aircraft paths in wide lenses need pieces.

## 3. Resolution and sampling
### 3.1 Drizzle (Fruchter & Hook 2002) and Bayer drizzle

```
sensor pixel shrunk by pixfrac p, mapped to the output, overlap area a:
W' = W + a w;   I' = (W I + a w y)/W'            [C: cdrizzlebox.c, BSD-3]
```
It preserves photometry and resolution, and removes geometric distortion [A]. Bayer drizzle treats each colour as a sparse image. Noise in neighbouring pixels is correlated when p > 0.
- Cost: 12 B per cell, 1 pass. At 2x output: 4 times the memory, 1.7 GB at 12 MP. Only possible for a crop.
- Empty red pixels in the nearest-sample form: 4-5 % at N=12, 0 % at N=30 [L].

### 3.2 Kernel regression (Wronski 2019; Lafenetre 2023)
```
for each output pixel, colour c, over the 3x3 nearest sensor pixels of colour c:
  w = R_i(p) * exp2(-0.5 d^T Omega^-1 d) ;   num_c += w y ;   den_c += w ;   out = num/den
R = exp2(-g * max(d_ref^2 - 2 s^2, 0) / max(2 local var, 2 s^2)),  then a 5x5 soft minimum
```
As in the current code of the IPOL authors [C, MIT]. Omega is a structure-tensor covariance; the code has since moved away from the IPOL paper [C].
- Claims: 100 ms per 12 MP frame on phones in 2019, basis of Night Sight merging [A]. Detail up to 2x, the limit set by the pixel area [A: IPOL]. The satellite version says it cannot hallucinate detail, because nothing is learned [A].
- Wronski compares with one reference frame. That is weak for stars at S/N below 1. Here the stack itself is the reference, which is better.
- Steered kernels turn noise into short lines when S/N is low. For stars use a **round** kernel.

**Round kernel of width h against today's two modes** [L]. Red channel, true star FWHM 2.2 px, 30 frames. S/N is for a star, per sqrt(N), +-4 %.

| | bilinear (N < 60) | nearest (N >= 60) | h = 0.35 px | h = 0.5 px | h = 0.7 px |
|---|---|---|---|---|---|
| Star FWHM | 2.97 | 2.29 | 2.36 | 2.50 | 2.70 |
| Star S/N | 0.76 | 0.71 | 0.82 | 0.82 | 0.79 |
| Pixel noise | 0.66 | 2.23 | 1.59 | 1.12 | 0.85 |
| Empty pixels at N=12 | 0 % | 5 % | 0 % | 0 % | 0 % |

The kernel gives nearly the sharpness of drizzle. Star S/N is about 15 % above nearest and 8 % above bilinear, which equals 33 % and 16 % more exposure. It uses 9 taps in place of 16, the same memory, and has no cliff. For green and for FWHM 1.6 px the kernel also wins. At FWHM 3.0 px it no longer beats bilinear in S/N, only in sharpness. For rejection, treat the kernel sum of one frame as one sample with noise `s*sqrt(sum w^2)/sum w`.

### 3.3 Iterative drizzle (Fruchter 2011; fiDrizzle-MU 2025)
```
x0 = drizzle(y);   repeat:  x += lowpass( drizzle( y_i - sample(x, pose_i) ) )
```
Loop form [M]. Claims: converges to a band-limited image without the drizzle artefacts, works with random dithers [A]. fiDrizzle-MU multiplies by a ratio instead, with less pixel correlation [A].
- Cost: image plus correction, 24 B per cell; 2-5 more passes over all frames.
- Best for bright stars in under-sampled images: most phone main cameras are not under-sampled, wide DSLR lenses often are [M].

### 3.4 IMCOM, Fast IMCOM, LUTRA
IMCOM (Rowe 2011) finds for each output pixel the input weights that give a chosen star shape with least noise: minimise `leakage + kappa * noise`, `T = -1/2 (A + kappa I)^-1 B` [M]. It gives control over PSF and noise [A]. Cost for the Roman survey: about 100 million core-hours [A: Cao 2026]. Not for a phone. PyIMCOM is MIT [C]. LUTRA (Schlanger 2026) claims proven optimal coaddition for under-sampled images and 1.25x S/N on ZTF data [A]; worth reading when arXiv is open.

### 3.5 ImageMM (Sukurdeep 2025) and online deconvolution (Hirsch 2011)
```
x <- x * clip( sum_i H_i^T (w_i y_i) / sum_i H_i^T (w_i (H_i x)),  1/k, k )
w_i = mask * huber(y_i - H_i x) / var_i;    H_i = star shape, then downsampling
```
Form as in a third-party implementation [C: SetiAstro, GPL-3]. No official ImageMM code was found.
- Claims: sharp latent images from Hyper Suprime-Cam frames, consistent photometry with the pipeline coadd, near real time on a GPU [A].
- Cost: 3 planes (x, numerator, denominator) plus FFT space; one full pass over all frames per iteration, 10-50 iterations [M]. Too slow in WebAssembly for 100 frames.
- Hirsch: updates image and blur frame by frame, so it streams in constant memory; it handles saturation and super-resolution [A]. It assumes one blur for the area.
- Failure: rings around stars, noise turned into false stars. Must stop early.
- **Cheap version for tripod frames:** the trail of each star is known exactly from the fitted rotation (length = 15"/s x cos(dec) x exposure). All frames share it in sky coordinates. So one deconvolution of the **finished stack** with a known line kernel replaces the multi-frame problem.

### 3.6 Deep learning
| Work | Claim | Risk |
|---|---|---|
| ASTERIS (Science 2026) | detection limit 1.0 mag deeper at 90 % completeness and purity on mock data, JWST and Subaru [A] | Transformer; learned image content; size and licence not checked |
| AstroSURE (2026) | better faint detection on Hubble; weak transfer to another telescope [A] | A phone has hundreds of sensor types |
| Self2Self + restore (Nature Astronomy 2025) | bounds the change per pixel [A] | Costly training |
| AstroClearNet, DIPLI (2025-26) | deep image prior, no training set [A] | The prior still fills in detail |
| FluxFlow (2026) | authors name "hallucination sources" as a problem of existing methods [A] | Generative |

**Recommendation:** none in the stacker. All use a learned or implicit image prior, which breaks "nothing is invented". One idea is safe and useful: **Noise2Self calibration**. It tunes the parameters of any classical filter from noisy data alone [A]. Split the frames into two half stacks A and B, then choose the filter strength `q` that minimises `|filter_q(A) - B|^2`.

## 4. Brightness and gradients
- **Scale per frame.** Robust ratio of star fluxes; done today. Clouds need a map: fit `log(flux ratio)` of the matched stars with a plane or quadratic surface, robustly, with weights from star S/N. Use it as `scale_i(p)` and in the weight of section 1.2. Needs about 100 stars. Cost: 6 numbers per frame.
- **Background matching.** Fit a smooth surface to the *difference* between frames, not to the frame, so nebulae cancel. Montage fits planes to pairwise overlaps and iterates until corrections are small [C, BSD-3]. LSST bins each visit, subtracts a reference visit and fits the difference; it warns that sources bias the fit when PSFs differ [C, GPL-3]. SWarp fits a mesh background per frame instead [M], which can remove nebulae.
- **Local normalisation** (PixInsight): fit `y_i = a_i(p) ref + b_i(p)` on tiles [M]. `b` is background matching, `a` is the extinction map. Fit `a` from stars only; fitted from pixels it follows noise.
- **One common gradient must be left.** The mean gradient of all frames cannot be known from the data; it is an editing choice. Watkins 2024: undetected light always biases sky models [A].

## 5. Landscape
No peer-reviewed method for "freeze ground" was found. These designs come from the geometry of a fixed tripod.
- **Ground mask in sensor coordinates.** On a tripod the ground does not move on the sensor, so one mask serves all frames.
  ```
  V0(p) = variance over frames with no alignment;   V1(p) = variance with sky alignment, read at frame pose
  ground if V0 is near the noise model and V1 is above it, near edges;  sky if stars move through p
  smooth with a graph cut or guided filter;  no texture: decide by connection to the frame border and brightness
  ```
  Google segments the sky with a neural network at low resolution, then an edge-aware guided filter, in under 0.5 s on a phone [A: Liba 2020]. That net is a classifier, so it invents no pixels, but it adds a model file.
- **Two stacks.** The sky stack skips ground *sensor* pixels. This removes the smeared horizon at its source; clipping only hides it. The ground stack needs no resampling, so it can stay one channel per Bayer pixel: 12 B per pixel, not 36. Blend with a feather of 4-10 px along the mask at reference time.
- **Failure:** trees in wind (use the reference frame there, or a longer average), water reflections, a moved tripod, sky seen through branches, clouds.
- **Star trails with gaps filled.** Lighten blend: `L = max(L, y_i)`, 4 B per Bayer pixel, 1 pass. The usual gap filling dilates or blends neighbour frames [M]. The app knows the rotation, so it can do better: for each gap, move frame i along its true path in steps of at most 1 px and take the maximum. Subtract the sky first; mask planes with section 2.6. This interpolates missing time, so label it in the app.
- **Maximum is biased.** The expected maximum of N noise samples grows, about +2.5 sigma for N=100 [M]. Use `max` only where a star passed, and the mean elsewhere.
- **Motion blur.** Best cure: shorter exposures. Liba 2019 chooses frame count and exposure from measured motion [A]. Afterwards: section 3.5, cheap version.

## 6. Summary by cost
| Method | Bytes per pixel (3 channels) | Passes | Streams | Reference licence |
|---|---|---|---|---|
| Today | 36 | 2 | yes | own |
| Position weight | 36 | 2 | yes | none needed |
| Seeded winsor mean | 36 | 2 (3) | yes | none needed |
| Round kernel, 3x3 | 36 | 2 | yes | MIT [C] |
| Temporal regions | 36 + 0.25 | 3 | yes | GPL-3, write new [C] |
| Radon trails | 36 + small | 2-3 | yes | GPL-3, write new [C] |
| Sky and ground stacks | 36 + 12 | 2 | yes | none needed |
| Star-trail maximum | 4 | 1 | yes | none needed |
| Iterative drizzle | 72 | 4-7 | yes | not checked |
| Proper coadd | 24-30, FFT tiles | 1-2 | by tile | not checked |
| ImageMM | 36, plus FFT space | 10-50 | by tile | GPL-3 port [C] |
| Median, ESD, biweight | 6 N or more | 1 per tile | no | BSD-3 (astropy) |

## 7. Ranked shortlist
Test all on synthetic frames with known truth and at least three real sessions. Common metrics: **S** = star S/N with the matched filter; **W** = star FWHM; **E** = RMS error against truth divided by the ideal RMS; **F** = share of pixels with error above 1 sigma of one frame.

| # | Candidate | Hypothesis | Deciding metric |
|---|---|---|---|
| 1 | Round kernel, h = 0.35-0.5 px, for all N (3.2) | Replaces both modes. S rises by 8 % or more against each; W is within 10 % of drizzle; no jump between 59 and 60 frames | S and W for N = 12, 30, 59, 60, 120 |
| 2 | Seeded winsor mean with noise model (2.2, 2.3) | With 2 hits per pixel at N = 10-20, F falls from above 50 % to below 0.5 %; E is at most 1.02 without outliers; same memory | F, E; star flux bias below 0.5 % |
| 3 | Ground mask in sensor coordinates, two stacks (5) | Smear at the horizon falls below 1 sigma, ground noise falls as 1/sqrt(N) | Error in a 50 px band at the horizon; mask overlap (IoU) above 0.97 |
| 4 | Temporal regions with grown masks (2.4, 2.5) | Residual trail flux falls 5x against per-pixel rules, with less than 1 % more noise | Mean residual along injected trails of 0.5-20 sigma; star flux bias |
| 5 | Radon trail mask (2.6) | Finds 95 % of trails longer than 300 px at 1 sigma per pixel, with less than 1 false trail per 20 frames | Recall and false alarms on injected trails, in the Milky Way too |
| 6 | Position weight (1.2) | Noise in frame corners falls 3-5 % in lenses with strong vignetting, for zero memory | Pixel variance and W in the outer 20 % |
| 7 | Extinction map per frame (4) | With thin moving clouds, large-scale brightness error of stars halves | Star flux scatter against the position in the image |
| 8 | Half-stack calibration of filters (3.6) | Chosen strength is within 5 % of the best strength known from truth | Error against truth at chosen and at best strength |
| 9 | Line deconvolution of the finished stack (3.5) | For trails of 2-5 px, elongation halves with no ring deeper than 1 % of the peak | Star axis ratio, ring depth, false stars |
| 10 | Star trails along the true path (5) | Gaps vanish; no trail wider than one star | Brightness ripple along trails, trail width |
| 11 | Two rounds of iterative drizzle, crop only (3.3) | W falls 5-10 % for stars under 2 px FWHM | W, S, time |

Do 1 and 2 first: they change one function each and keep memory constant. 4 and 5 need the robust centre from 2. Not recommended now: proper coadd, IMCOM, full ImageMM, any learned denoiser.

## 8. Simulations for this note
Python and numpy, noise sigma 1. These show direction, not final numbers; the project's own generator must confirm them.
- *Rejection:* 20 000 independent pixels, equal weights, truth 0, `k` random samples get +A. "Today" is a port of `Cell::add` and `Cell::prune` with the 0.5 sigma floor.
- *Sampling:* RGGB, 33 x 33 px, 60 trials, uniform random shifts, Gaussian star, no rotation, no lens error, exact alignment. Tracked frames without dither will be worse for all sparse methods. S/N error is about 4 %.
- *Weights:* 100 frames, 400 trials, log-normal FWHM, 20 % scatter in transparency.

## 9. Sources
Opened as abstract [A]:
[Zackay & Ofek 2017 I](https://consensus.app/papers/details/w:56da4dea-863a-4aa0-9ce2-6cd4a801cd64/?utm_source=claude_desktop) · [II](https://consensus.app/papers/details/w:3d246f84-d2ad-4469-90fc-60e5fa10a25b/?utm_source=claude_desktop) · [Mandelbaum 2023](https://consensus.app/papers/details/w:6ba1c3e8-87fa-48f8-9244-ced8fdb824a2/?utm_source=claude_desktop) · [Jiang 2014](https://consensus.app/papers/details/w:59e1841c-0c8b-46ff-9ef1-9552bddb5d1d/?utm_source=claude_desktop) · [Annis 2014](https://consensus.app/papers/details/w:1c9ee154-75ea-4c25-b4d6-8cbb3d739a21/?utm_source=claude_desktop) · [Gruen 2014](https://consensus.app/papers/details/w:e1a76d85-e841-4266-a4a2-4bc85c0f1b75/?utm_source=claude_desktop) · [Desai 2016](https://consensus.app/papers/details/w:6282967b-c842-48bb-99d9-edf72be645ad/?utm_source=claude_desktop) · [Akhlaghi 2026](https://consensus.app/papers/details/w:17e40b42-5f02-4d07-aea7-85076e5dca0e/?utm_source=claude_desktop) · [Rosner 1983](https://consensus.app/papers/details/w:7980913a-c640-4433-8445-ad5f9bc57cf3/?utm_source=claude_desktop) · [Jain & Chlamtac 1985](https://consensus.app/papers/details/w:d1f14443-7044-4f99-9011-52b423799f42/?utm_source=claude_desktop) · [Nir 2018](https://consensus.app/papers/details/w:3639c6a3-61b4-45b1-89f4-5c4913183456/?utm_source=claude_desktop) · [Stark](https://consensus.app/papers/details/w:1e2efda8-b2c5-4d54-8c2b-21f1cd7f6c45/?utm_source=claude_desktop) · [Fruchter & Hook 2002](https://consensus.app/papers/details/w:9be22d96-2ac6-4936-a22b-f5ef35463d45/?utm_source=claude_desktop) · [Fruchter 2011](https://consensus.app/papers/details/w:e4f028c6-8fe3-4fbe-8cb3-d0796e12cbc9/?utm_source=claude_desktop) · [fiDrizzle-MU 2025](https://consensus.app/papers/details/w:290bfb60-2de1-492a-9a03-dca0da6232f4/?utm_source=claude_desktop) · [Wronski 2019](https://consensus.app/papers/details/w:32353ced-b69d-4667-b4aa-42bbbc5f61ff/?utm_source=claude_desktop) · [Lafenetre 2023, IPOL](https://consensus.app/papers/details/w:0c2c1e25-30ba-49f8-83ff-42fa058bc3a8/?utm_source=claude_desktop) · [Lafenetre 2023, satellites](https://consensus.app/papers/details/w:c2176bfc-968e-422b-8ade-dff31a19afb4/?utm_source=claude_desktop) · [Rowe 2011](https://consensus.app/papers/details/w:a3bf9e15-3f5e-4387-bc99-73bca680ebd5/?utm_source=claude_desktop) · [Cao 2026, Fast IMCOM](https://consensus.app/papers/details/w:a03b3087-5431-4603-a751-214cf676b731/?utm_source=claude_desktop) · [Schlanger 2026](https://consensus.app/papers/details/w:61883750-3348-40e6-b3fd-9bba369c60af/?utm_source=claude_desktop) · [Sukurdeep 2025](https://consensus.app/papers/details/w:42e9fa3a-0a0e-4e37-bb80-1cf9a26b3b17/?utm_source=claude_desktop) · [Hirsch 2011](https://consensus.app/papers/details/w:35be1714-7b89-4ec5-8b83-dd4213f668fd/?utm_source=claude_desktop) · [ASTERIS 2026](https://consensus.app/papers/details/w:a31114ef-c942-4d52-89a5-d8c52b697ee4/?utm_source=claude_desktop) · [AstroSURE 2026](https://consensus.app/papers/details/w:f04295f9-974d-4dd8-a561-6dc52cb82ae6/?utm_source=claude_desktop) · [Liu 2025, Self2Self](https://consensus.app/papers/details/w:d43d9428-2b5c-4842-9137-b31d32a32394/?utm_source=claude_desktop) · [AstroClearNet 2025](https://consensus.app/papers/details/w:d5a9dfd7-d73a-45f3-9afd-d0602f2fe35d/?utm_source=claude_desktop) · [DIPLI 2026](https://consensus.app/papers/details/w:9f3b04de-2b21-4178-b52a-1411aab15af5/?utm_source=claude_desktop) · [FluxFlow 2026](https://consensus.app/papers/details/w:3b8972db-3070-44b5-a18d-b42b6bd307f2/?utm_source=claude_desktop) · [Noise2Self 2019](https://consensus.app/papers/details/w:bef306b8-3d95-4744-aa3c-9046f13aec05/?utm_source=claude_desktop) · [Watkins 2024](https://consensus.app/papers/details/w:834d5ef3-2449-448f-9304-e21166b24217/?utm_source=claude_desktop) · [Liba 2019](https://consensus.app/papers/details/w:4fd68bbe-56f2-4fb5-860d-ea2c157fdaa3/?utm_source=claude_desktop) · [Liba 2020](https://consensus.app/papers/details/w:68cfe87f-82f0-41f3-a426-afd16725abf0/?utm_source=claude_desktop)

Opened as text or code on GitHub [C]:
`lsst-dm/dmtn-015` (index.rst) · `lsst-dm/dmtn-080` (DMTN-080.tex) · `lsst/drp_tasks` (assemble_coadd.py) · `lsst/meas_algorithms` (maskStreaks.py) · `lsst/pipe_tasks` (matchBackgrounds.py) · `astromatic/swarp` (coadd.c) · `Caltech-IPAC/Montage` (montageBgModel.c) · `spacetelescope/drizzle` (cdrizzlebox.c) · `spacetelescope/acstools` (findsat_mrt.py) · `guynir42/pyradon` (frt.py) · `Jamy-L/Handheld-Multi-Frame-Super-Resolution` (shaders) · `deepskystacker/DSS` (avx_output.cpp, BSD-3) · `astropy/astropy` (biweight.py) · `setiastro/setiastrosuitepro` (mfdeconv.py) · `Roman-HLIS-Cosmology-PIT/pyimcom` (licence only)
