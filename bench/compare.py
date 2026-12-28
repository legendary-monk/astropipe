#!/usr/bin/env python3
"""Compares linear stacks (FITS) of the same frames.

Usage: compare.py [--sky MASK.png] NAME=FILE.fits...

With a mask, only its white part counts. The mask can be smaller than the picture.

All values are independent of brightness scaling, so different programs compare fairly.
  snr         signal of bright stars (rank 100 to 400) against the noise of empty sky, green only
  all         the same with the best sum of all three colours. Noise that the colours share counts
  fwhm        star width in pixels, centre and corners
  elongation  0 is round, centre and corners
"""
import sys

import numpy as np
from astropy.io import fits
from PIL import Image
from scipy import ndimage as nd


def background(image):
    """Smooth sky level.

    Uses all pixels of each 8x8 block. Taking single pixels would copy their noise into the
    background, which penalises stacks that were not smoothed by interpolation.
    """
    h, w = image.shape
    blocks = np.median(image.reshape(h // 8, 8, w // 8, 8), axis=(1, 3))
    return nd.zoom(nd.median_filter(blocks, 9), 8, order=1, grid_mode=True, mode="nearest")


def open_sky(mask, w, h):
    """True for pixels far enough from the landscape."""
    if mask is None:
        return np.ones((h, w), bool)
    sky = np.asarray(Image.open(mask).convert("L")) > 127
    near = nd.distance_transform_edt(np.pad(sky, 40, mode="edge"))[40:-40, 40:-40]
    scale = (h / sky.shape[0], w / sky.shape[1])
    return nd.zoom(near, scale, order=1, grid_mode=True, mode="nearest") * scale[0] > 40


def measure(path, mask=None):
    data = np.nan_to_num(fits.getdata(path).astype(np.float32))
    data = (data if data.ndim == 3 else data[None])[:, : data.shape[-2] // 8 * 8, : data.shape[-1] // 8 * 8]
    colours = [c - background(c) for c in data]
    green = colours[len(colours) // 2]
    h, w = green.shape
    use = open_sky(mask, w, h)
    sums = nd.uniform_filter(green, 7) * 49
    peaks = np.argwhere((green == nd.maximum_filter(green, 9)))
    peaks = [(y, x) for y, x in peaks if 40 < y < h - 40 and 40 < x < w - 40 and use[y, x]]
    # The same rank by brightness is nearly the same star in every stack. The first ranks
    # can be saturated.
    peaks.sort(key=lambda p: -sums[p])
    peaks = peaks[100:400]

    # Noise of the same aperture on empty sky. Covers correlation between pixels.
    use = use[43:-43:7, 43:-43:7]
    sky = sums[43:-43:7, 43:-43:7][use]
    noise = 1.4826 * np.median(np.abs(sky - np.median(sky)))

    flux, empty = [], []
    for c in colours:
        total = nd.uniform_filter(c, 7) * 49
        flux.append(np.median([total[p] for p in peaks]))
        empty.append(total[43:-43:7, 43:-43:7][use])
    empty = np.array(empty)
    empty -= np.median(empty, axis=1, keepdims=True)
    # Without stars and nebulae.
    empty = empty[:, (np.abs(empty) < 4.5 * np.median(np.abs(empty), axis=1, keepdims=True)).all(0)]
    both = np.sqrt(flux @ np.linalg.solve(np.atleast_2d(np.cov(empty)), flux))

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
    return np.median([sums[p] for p in peaks]) / noise, both, centre, corner, (w, h)


if __name__ == "__main__":
    print(f"{'':12}{'snr':>8}{'all':>8}{'fwhm centre/corner':>22}{'elongation centre/corner':>27}{'size':>14}")
    args = sys.argv[1:]
    mask = args[1] if args[:1] == ["--sky"] else None
    for arg in args[2 if mask else 0 :]:
        name, path = arg.split("=", 1)
        snr, both, a, b, size = measure(path, mask)
        print(f"{name:12}{snr:8.0f}{both:8.0f}{a[0]:14.2f} /{b[0]:6.2f}{a[1]:19.3f} /{b[1]:6.3f}{size[0]:9}x{size[1]}")
