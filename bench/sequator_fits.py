#!/usr/bin/env python3
"""Turns a TIFF from Sequator into a linear FITS file in the colours of the camera.

Usage: sequator_fits.py FRAME.dng IN.tif OUT.fits
       sequator_fits.py 9,NUMBERS,FROM,SRGB,TO,CAMERA IN.tif OUT.fits   (for RAW files without the matrix)

Sequator writes sRGB: LibRaw multiplies the camera colours by a matrix, then a curve follows.
Both steps are exact, so this script takes them back. Without that, the comparison would punish
Sequator for colours and for brightness steps that are not errors.
"""
import sys

import numpy as np
import tifffile
from astropy.io import fits

frame, source, target = sys.argv[1:]
if "," in frame:
    back = np.array([float(v) for v in frame.split(",")]).reshape(3, 3)
else:
    tags = tifffile.TiffFile(frame).pages[0].tags
    m = np.array(tags["ColorMatrix1"].value, float).reshape(-1, 2)
    camera = (m[:, 0] / m[:, 1]).reshape(3, 3)  # XYZ to camera
    srgb = np.array([[0.412453, 0.357580, 0.180423], [0.212671, 0.715160, 0.072169], [0.019334, 0.119193, 0.950227]])
    back = camera @ srgb
back /= back.sum(1, keepdims=True)

v = tifffile.imread(source).astype(np.float64) / 65535
linear = np.where(v <= 0.04045, v / 12.92, ((v + 0.055) / 1.055) ** 2.4)
image = np.einsum("ij,hwj->ihw", back, linear).astype(np.float32) * 65535
fits.writeto(target, image, overwrite=True)
