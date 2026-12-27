#!/usr/bin/env python3
"""Writes sensor data from FITS files as DNG files, for programs that cannot read FITS.

Usage: fits_dng.py OUT_DIR FILE.fit...    The sensor values do not change.
"""
import os
import sys

import numpy as np
import tifffile
from astropy.io import fits

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
matrix = [23985, -8545, -3905, -4458, 13267, 891, -2006, 3160, 8033]
for path in sys.argv[2:]:
    with fits.open(path) as f:
        data, head = f[0].data.astype(np.uint16), f[0].header
        seconds, start = head.get("EXPTIME", 1), head.get("DATE-OBS", "2026-01-01T00:00:00")
    pattern = bytes("RGB".index(c) for c in head["BAYERPAT"])
    tags = [
        (271, "s", 0, "Camera", True),
        (272, "s", 0, "Camera", True),
        (274, "H", 1, 1, True),
        (306, "s", 0, start[:19].replace("-", ":").replace("T", " "), True),
        (33421, "H", 2, (2, 2), True),
        (33422, "B", 4, pattern, True),
        (33434, "2I", 1, (int(seconds * 1000), 1000), True),
        (50706, "B", 4, bytes((1, 4, 0, 0)), True),
        (50708, "s", 0, "Camera", True),
        (50714, "H", 1, 0, True),
        (50717, "H", 1, 65535, True),
        (50721, "2i", 9, [v for m in matrix for v in (m, 10000)], True),
        (50728, "2I", 3, (1, 1, 1, 1, 1, 1), True),
        (50778, "H", 1, 21, True),
    ]
    name = os.path.splitext(os.path.basename(path))[0] + ".dng"
    tifffile.imwrite(f"{out}/{name}", data, photometric=32803, extratags=tags, metadata=None, software="fits_dng")
