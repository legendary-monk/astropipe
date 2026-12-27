#!/usr/bin/env python3
"""Error of a stacked landscape against the exact picture, in sensor steps of one frame (green).

Usage: landscape.py DIR NAME=FILE.fits...

DIR comes from `cargo run --release -p astro-lab --example land -- DIR`. The files are stacks of
DIR/frames on the middle frame. Smooth differences of sky and ground are not counted: they are light
pollution, and an editor removes them.
"""
import sys

import numpy as np
from astropy.io import fits
from scipy import ndimage as nd

root = sys.argv[1]
raw = lambda name: np.fromfile(f"{root}/{name}.f32", "<f4")
W = 1024
passed = raw("pass").reshape(-1, W)
y, x = np.mgrid[-1 : 1 : passed.shape[0] * 1j, -1 : 1 : W * 1j]
smooth = np.stack([np.ones_like(x), x, y, x * x, x * y, y * y], -1)


# Distance from the horizon in pixels.
RINGS = ((8, 24), (4, 8), (1, 4))


def region(name):
    """True sky and the distance from the horizon. The horizon moves a little between the photos, so
    each picture needs the horizon at its own position."""
    sky = np.frombuffer(open(f"{root}/{name}.pgm", "rb").read().split(b"255\n", 1)[1], np.uint8).reshape(-1, W) > 0
    return sky, nd.distance_transform_edt(sky) * sky + nd.distance_transform_edt(~sky) * ~sky


def errors(image, truth, mask):
    sky, near = region(mask)
    image = image / passed
    rest = np.zeros_like(image)
    edge = np.zeros_like(sky)
    edge[40:-12, 40:-40] = True
    # Pixels on the line itself are part sky, part ground.
    whole = edge & (near >= 2) & np.isfinite(image)
    # First without stars, which shows the noise. Then with all stars that no program saturates, which
    # also shows lost or blurred stars.
    good, stars = whole & (truth < 20), whole & (truth < 600)
    for part in (sky, ~sky):
        # Level, smooth difference and brightness scale, without the border and without outliers.
        use = part & edge & (near > 30) & (truth < 1500)
        a = np.concatenate([smooth, truth[..., None]], -1)
        for _ in range(5):
            c = np.linalg.lstsq(a[use], image[use], rcond=None)[0]
            r = (image - a @ c) / c[-1]
            use &= np.abs(r) < 4 * 1.4826 * np.median(np.abs(r[use]))
        rest[part] = r[part]
    rms = lambda m, kind=good: np.sqrt((rest[m & kind] ** 2).mean())
    rings = [(near > a) & (near <= b) for a, b in RINGS]
    return rms(sky & (near > 24)), *map(rms, rings), rms(~sky & (near > 24)), *(rms(m, stars) for m in rings)


names = "".join(f"{f'{a}-{b} px':>9}" for a, b in RINGS)
print(f"{'':28}{'sky':>8}{names}{'ground':>8}   with stars:{names}")
rows = [
    ("astro-pipe", raw("ours"), raw("truth-ours"), "sky-ours"),
    ("astro-pipe, soft", raw("ours-soft"), raw("truth-ours"), "sky-ours"),
]
for arg in sys.argv[2:]:
    name, path = arg.split("=", 1)
    data = fits.getdata(path).astype(np.float32)
    rows.append((name, data[1], raw("truth-middle"), "sky"))
for name, image, truth, mask in rows:
    a, *b, c, d, e, f = errors(image.reshape(-1, W).astype(np.float64), truth.reshape(-1, W).astype(np.float64), mask)
    print(f"{name:28}{a:8.2f}" + "".join(f"{v:9.2f}" for v in b) + f"{c:8.2f}{'':14}{d:9.2f}{e:9.2f}{f:9.2f}")
