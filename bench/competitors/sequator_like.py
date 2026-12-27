#!/usr/bin/env python3
"""EMULATION of a Sequator-like stack. This is not Sequator and must never be reported as Sequator.

Sequator is closed source and Windows only. This script follows its public manual:
  documented  base image = middle file by name; stars aligned to the base image;
              "select best pixels" = sigma-clipping average with three iterations;
              "remove dynamic noises" = hot pixels found without dark frames;
              "reduce distortion effects" = star distortion analysed and corrected;
              "freeze ground" = sky and ground stacked separately; 16-bit TIFF output, linear.
  assumed     AHD debayer (Sequator uses LibRaw, the method is not stated), cubic polynomial per
              frame as distortion model, Lanczos resampling, rejection limit of 3 deviations,
              hot pixel test, feather width. Where the manual is silent the better choice is used.
  left out    everything that changes the look: auto brightness, HDR, light pollution, star light.

Usage: sequator_like.py INPUT_DIR OUTPUT_BASE [--mask sky.png] [--feather 40]
  Writes OUTPUT_BASE.fits and OUTPUT_BASE.tif. In the mask, white is sky; it turns on freeze ground.
"""
import argparse
import os
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

import astroalign
import cv2
import numpy as np
import rawpy
import sep
import tifffile
from astropy.io import fits

RAW = (".dng", ".cr2", ".cr3", ".nef", ".arw", ".raf", ".orf", ".rw2")
FITS = (".fit", ".fits")
KAPPA, ITERATIONS = 3.0, 3
cv2.setNumThreads(1)  # frames already run in parallel


def is_fits(path):
    return path.lower().endswith(FITS)


def read_fits(path):
    with fits.open(path) as hdus:
        hdu = next(h for h in hdus if h.data is not None)
        cfa = np.clip(hdu.data.astype(np.float32), 0, 65535).astype(np.uint16)
        return cfa, hdu.header.get("BAYERPAT", "RGGB").strip()


def surroundings(cfa):
    """Median of the eight nearest photosites of the same colour."""
    h, w = cfa.shape
    p = np.pad(cfa, 2, mode="reflect")
    return np.median([p[y : y + h, x : x + w] for y in (0, 2, 4) for x in (0, 2, 4) if (y, x) != (2, 2)], axis=0)


def find_hot_pixels(paths):
    """Single bright photosites that stay in place. A star also lights the direct neighbours."""
    picked = [paths[i] for i in sorted({round(i) for i in np.linspace(0, len(paths) - 1, 15)})]
    frames = []
    for path in picked:
        if is_fits(path):
            frames.append(read_fits(path)[0])
        else:
            with rawpy.imread(path) as raw:
                frames.append(raw.raw_image_visible.copy())
    still = np.median(frames, axis=0).astype(np.float32)
    excess = still - surroundings(still)
    noise = 1.4826 * np.median(np.abs(excess))
    h, w = excess.shape
    p = np.pad(excess, 1, mode="reflect")
    near = np.max([p[y : y + h, x : x + w] for y in (0, 1, 2) for x in (0, 1, 2) if (y, x) != (1, 1)], axis=0)
    return (excess > 6 * noise) & (near < 0.25 * excess + 2 * noise)


def load(path, hot):
    """Linear RGB, 16 bit, camera colour."""
    if is_fits(path):
        cfa, pattern = read_fits(path)
        cfa[hot] = surroundings(cfa)[hot]
        # OpenCV names a pattern after its second row, second and third column.
        code = {"RGGB": cv2.COLOR_BayerBG2RGB_EA, "BGGR": cv2.COLOR_BayerRG2RGB_EA,
                "GRBG": cv2.COLOR_BayerGB2RGB_EA, "GBRG": cv2.COLOR_BayerGR2RGB_EA}[pattern]
        return cv2.cvtColor(cfa, code)
    with rawpy.imread(path) as raw:
        cfa = raw.raw_image_visible
        cfa[hot] = surroundings(cfa)[hot]
        return raw.postprocess(
            gamma=(1, 1), no_auto_bright=True, output_bps=16, user_wb=[1, 1, 1, 1], user_flip=0,
            output_color=rawpy.ColorSpace.raw, demosaic_algorithm=rawpy.DemosaicAlgorithm.AHD,
        )


def find_stars(rgb, sky):
    green = np.ascontiguousarray(rgb[..., 1].astype(np.float32))
    back = sep.Background(green, bw=64, bh=64)
    kernel = np.outer([1, 2, 3, 2, 1], [1, 2, 3, 2, 1]).astype(np.float32)
    found = sep.extract(green - back.back(), 4.0, err=back.rms(), minarea=4, filter_kernel=kernel)
    h, w = green.shape
    x, y = found["x"], found["y"]
    keep = (x > 5) & (y > 5) & (x < w - 6) & (y < h - 6)
    if sky is not None:
        keep &= sky[np.clip(y.round().astype(int), 0, h - 1), np.clip(x.round().astype(int), 0, w - 1)] > 0.5
    found = found[keep]
    order = np.argsort(-found["flux"])[:1500]
    return np.column_stack([found["x"][order], found["y"][order]])


def terms(p, size, degree):
    x, y = ((p - np.array(size) / 2) / max(size)).T
    return np.stack([x**i * y**j for i in range(degree + 1) for j in range(degree + 1 - i)], axis=-1)


def fit(base, stars, size):
    """Polynomial from base image to frame coordinates, or None."""
    try:
        first, _ = astroalign.find_transform(base[:80], stars[:80], max_control_points=60)
    except Exception:  # astroalign raises several types when no match exists
        return None
    guess = first(base)
    result = None
    for radius, degree in ((6.0, 1), (4.0, 2), (2.0, 3), (1.5, 3)):
        d = np.linalg.norm(guess[:, None] - stars[None], axis=2)
        nearest = d.argmin(1)
        ok = d[np.arange(len(base)), nearest] < radius
        if ok.sum() < 12:
            return result
        if ok.sum() < 40:
            degree = 1
        a, b = terms(base[ok], size, degree), stars[nearest[ok]]
        good = np.ones(len(a), bool)
        for _ in range(4):
            c = np.linalg.lstsq(a[good], b[good], rcond=None)[0]
            r = np.linalg.norm(a @ c - b, axis=1)
            good = r < max(3 * np.median(r[good]), 0.05)
        guess = terms(base, size, degree) @ c
        result = (c, degree)
    return result


def warp(rgb, model):
    h, w = rgb.shape[:2]
    c, degree = model
    # The mapping is smooth, so it is computed on a coarse grid.
    step = 16
    gx, gy = np.meshgrid(np.arange(0, w + step, step), np.arange(0, h + step, step))
    grid = (terms(np.column_stack([gx.ravel(), gy.ravel()]).astype(float), (w, h), degree) @ c).reshape(*gx.shape, 2)
    fx, fy = np.meshgrid(np.arange(w, dtype=np.float32) / step, np.arange(h, dtype=np.float32) / step)
    mx, my = (cv2.remap(grid[..., i].astype(np.float32), fx, fy, cv2.INTER_LINEAR) for i in (0, 1))
    out = cv2.remap(rgb.astype(np.float32), mx, my, cv2.INTER_LANCZOS4, borderValue=0)
    inside = (mx >= 0) & (my >= 0) & (mx <= w - 1) & (my <= h - 1)
    out = np.clip(out + 0.5, 1, 65535).astype(np.uint16)
    out[~inside] = 0  # 0 means no data
    return out


def best_pixels(cube, workers):
    """Sigma-clipping average over the first axis, three iterations."""
    out = np.zeros(cube.shape[1:], np.float32)

    def rows(y):
        v = cube[:, y : y + 32].astype(np.float32)
        ok = v > 0
        for _ in range(ITERATIONS):
            n = np.maximum(ok.sum(0), 1)
            mean = (v * ok).sum(0, dtype=np.float64) / n
            sd = np.sqrt((((v - mean) ** 2) * ok).sum(0, dtype=np.float64) / n)
            ok &= np.abs(v - mean) <= KAPPA * np.maximum(sd, 1e-3)
        out[y : y + 32] = (v * ok).sum(0, dtype=np.float64) / np.maximum(ok.sum(0), 1)

    with ThreadPoolExecutor(workers) as pool:
        list(pool.map(rows, range(0, out.shape[0], 32)))
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("input")
    ap.add_argument("output")
    ap.add_argument("--mask")
    ap.add_argument("--feather", type=float, default=40)
    args = ap.parse_args()
    files = sorted(f for f in os.listdir(args.input) if f.lower().endswith(RAW + FITS))
    if len(files) < 4:
        sys.exit("needs four or more images")
    workers = os.cpu_count() or 1
    middle = len(files) // 2
    paths = [os.path.join(args.input, f) for f in files]
    hot = find_hot_pixels(paths)
    print(f"hot pixels: {hot.sum()}")
    base = load(paths[middle], hot)
    h, w = base.shape[:2]
    sky = None
    if args.mask:
        sky = cv2.imread(args.mask, cv2.IMREAD_GRAYSCALE).astype(np.float32) / 255
        if sky.shape != (h, w):
            sys.exit("the mask must have the size of the frames")
    base_stars = find_stars(base, sky)

    with tempfile.TemporaryDirectory(dir=os.path.dirname(os.path.abspath(args.output))) as tmp:
        cube = lambda name: np.lib.format.open_memmap(os.path.join(tmp, name), "w+", np.uint16, (len(files), h, w, 3))
        aligned = cube("sky.npy")
        still = cube("ground.npy") if sky is not None else None

        def one(i):
            rgb = load(paths[i], hot)
            if still is not None:
                still[i] = np.maximum(rgb, 1)
            if i == middle:
                aligned[i] = np.maximum(rgb, 1)
                return True
            model = fit(base_stars, find_stars(rgb, sky), (w, h))
            if model is None:
                return False
            aligned[i] = warp(rgb, model)
            return True

        with ThreadPoolExecutor(workers) as pool:
            used = list(pool.map(one, range(len(files))))
        for name, ok in zip(files, used):
            if not ok:
                print(f"not aligned: {name}")
        result = best_pixels(aligned, workers)
        if still is not None:
            alpha = cv2.GaussianBlur(sky, (0, 0), args.feather / 2)[..., None]
            result = alpha * result + (1 - alpha) * best_pixels(still, workers)
    print(f"frames used: {sum(used)} of {len(files)}")

    result = np.clip(result + 0.5, 0, 65535).astype(np.uint16)
    tifffile.imwrite(args.output + ".tif", result, photometric="rgb")
    header = fits.Header({"CREATOR": "Sequator-like emulation, not Sequator", "STACKCNT": sum(used)})
    fits.writeto(args.output + ".fits", np.moveaxis(result, -1, 0), header, overwrite=True)


main()
