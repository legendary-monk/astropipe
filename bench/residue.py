#!/usr/bin/env python3
"""Shows what a stack keeps of the satellites.

Usage: residue.py NAME=WITH.fits,WITHOUT.fits...

Both stacks come from the same program and from the same synthetic frames, once with and once without
satellites (`write_frames ... busy` and `write_frames ... busy clean`).
  area     percent of the sky where the difference is above 3 times the noise of the stack
  worst    difference in noise units that only 0.1 % of the sky exceeds
"""
import sys

import astroalign
import numpy as np
from astropy.io import fits
from scipy import ndimage as nd

from compare import background


def read(path):
    data = np.nan_to_num(fits.getdata(path).astype(np.float32))
    green = data[len(data) // 2]
    green = green[: green.shape[0] // 8 * 8, : green.shape[1] // 8 * 8]
    return green - background(green)


def on_same_grid(a, b):
    """Puts a on the grid of b: a program can take another base frame when the photos differ."""
    h, w = (min(m, n) for m, n in zip(a.shape, b.shape))
    if abs(np.corrcoef(a[:h, :w].ravel(), b[:h, :w].ravel())[0, 1]) > 0.98:
        return a[:h, :w], b[:h, :w], False
    t, _ = astroalign.find_transform(a, b, detection_sigma=8, max_control_points=100)
    m = t.inverse.params
    # Rows come first here, columns come first in the transform.
    moved = nd.affine_transform(a, m[1::-1, 1::-1], (m[1, 2], m[0, 2]), output_shape=b.shape, order=3)
    return moved, b, True


print(f"{'':16}{'area %':>8}{'worst':>8}")
for arg in sys.argv[1:]:
    name, paths = arg.split("=", 1)
    dirty, clean, moved = on_same_grid(*(read(p) for p in paths.split(",")))
    # Satellites are wider than one pixel.
    dirty, clean = nd.uniform_filter(dirty, 3), nd.uniform_filter(clean, 3)
    noise = 1.4826 * np.median(np.abs(clean - np.median(clean)))
    stars = nd.binary_dilation(clean > 5 * noise, iterations=4)
    sky = np.zeros_like(stars)
    sky[40:-40, 40:-40] = True
    # Programs scale the brightness from the frames.
    lit = stars & (clean > 20 * noise)
    gain = np.median(dirty[lit] / clean[lit])
    d = np.abs(dirty / gain - clean)[sky & ~stars] / noise
    print(f"{name:16}{100 * (d > 3).mean():8.3f}{np.quantile(d, 0.999):8.1f}{'  other base frame' if moved else ''}")
