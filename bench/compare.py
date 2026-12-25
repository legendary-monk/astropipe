#!/usr/bin/env python3
"""Compares linear stacks (FITS) of the same frames.

Usage: compare.py NAME=FILE.fits...

All values are independent of brightness scaling, so different programs compare fairly.
  snr         signal of bright stars (rank 100 to 400) against the noise of empty sky
  fwhm        star width in pixels, centre and corners
  elongation  0 is round, centre and corners
"""
import sys

import numpy as np
from astropy.io import fits
from scipy import ndimage as nd


def background(image):
    """Smooth sky level.

    Uses all pixels of each 8x8 block. Taking single pixels would copy their noise into the
    background, which penalises stacks that were not smoothed by interpolation.
    """
    h, w = image.shape
    blocks = np.median(image.reshape(h // 8, 8, w // 8, 8), axis=(1, 3))
    return nd.zoom(nd.median_filter(blocks, 9), 8, order=1, grid_mode=True, mode="nearest")


def measure(path):
    data = fits.getdata(path).astype(np.float32)
    green = np.nan_to_num(data[1] if data.ndim == 3 else data)
    green = green[: green.shape[0] // 8 * 8, : green.shape[1] // 8 * 8]
    green = green - background(green)
    h, w = green.shape
    sums = nd.uniform_filter(green, 7) * 49
    peaks = np.argwhere((green == nd.maximum_filter(green, 9)))
    peaks = [(y, x) for y, x in peaks if 40 < y < h - 40 and 40 < x < w - 40]
    # The same rank by brightness is nearly the same star in every stack. The first ranks
    # can be saturated.
    peaks.sort(key=lambda p: -sums[p])
    peaks = peaks[100:400]

    # Noise of the same aperture on empty sky. Covers correlation between pixels.
    sky = sums[43:-43:7, 43:-43:7].ravel()
    noise = 1.4826 * np.median(np.abs(sky - np.median(sky)))

    grid = np.mgrid[-5:6, -5:6]
    window = np.exp(-(grid**2).sum(0) / (2 * 2.0**2))
    centre, corner = [], []
    for y, x in peaks:
        c = np.zeros(2)
        for _ in range(8):
            d = grid - c[:, None, None]
            v = green[y - 5 : y + 6, x - 5 : x + 6] * np.exp(-(d**2).sum(0) / 8)
            step = 2 * (v * d).sum((1, 2)) / v.sum()
            c = np.clip(c + step, -2, 2)
        m = np.array([[(v * d[i] * d[j]).sum() for j in (0, 1)] for i in (0, 1)]) / v.sum()
        e = np.clip(np.linalg.eigvalsh(m), 0.05, 3.8)
        short, long = np.sqrt(1 / (1 / e - 1 / 4))
        r = np.hypot(y / h - 0.5, x / w - 0.5)
        row = (2.355 * np.sqrt(short * long), 1 - short / long)
        (centre if r < 0.2 else corner if r > 0.45 else []).append(row)
    centre, corner = np.median(centre, 0), np.median(corner, 0)
    return np.median([sums[p] for p in peaks]) / noise, centre, corner, (w, h)


print(f"{'':12}{'snr':>8}{'fwhm centre/corner':>22}{'elongation centre/corner':>27}{'size':>14}")
for arg in sys.argv[1:]:
    name, path = arg.split("=", 1)
    snr, a, b, size = measure(path)
    print(f"{name:12}{snr:8.0f}{a[0]:14.2f} /{b[0]:6.2f}{a[1]:19.3f} /{b[1]:6.3f}{size[0]:9}x{size[1]}")
