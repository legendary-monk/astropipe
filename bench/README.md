# Comparison with Siril

100 synthetic frames, 2048x1536, 6 s, untracked, with satellites, hot pixels and a sky gradient.
Siril 1.2.1 ran `siril.ssf`: debayer, register, stack with 3-sigma rejection, no tuning.

| | Siril | astro-pipe, 84 frames | astro-pipe, all |
|---|---|---|---|
| Frames used | 84 of 100 | 84 | 100 of 100 |
| Star signal to noise | 37 | 37 | 40 |
| Star width, centre / corner (px) | 2.20 / 2.32 | 2.00 / 2.00 | 2.01 / 2.01 |
| Star elongation, centre / corner | 0.060 / 0.108 | 0.058 / 0.079 | 0.069 / 0.079 |
| Time | 35 s | 12 s | 13 s, edit included |
| Working files | 3.3 GB | none | none |

With the same number of frames, noise is equal. The gains are sharper stars and no lost frames.

Limits of this result:

- Synthetic frames only, one scene. The generator belongs to this project. Real frames are still missing.
- The 84 frames are the first 84, not the same 84 that Siril accepted.
- An experienced Siril user can choose better settings.

## Repeat

```sh
cargo run --release -p astro-synth --example write_frames -- /tmp/bench/lights 100 2048 1536 3500
(cd /tmp/bench && siril-cli -d . -s "$OLDPWD/bench/siril.ssf")
cargo run --release -p astro-pipe -- /tmp/bench/lights -o /tmp/bench/ours
python3 bench/compare.py siril=/tmp/bench/siril.fit astro-pipe=/tmp/bench/ours.fits   # numpy, scipy, astropy
```
