# Data of the star map

`stars.bin`, `colours.bin`, `deep.bin` and `chart.json` come from the npm package [d3-celestial](https://www.npmjs.com/package/d3-celestial) 0.7.35 by Olaf Frohn, except for 71 objects in `chart.json`. `scripts/sky-data.mjs` makes them. The stars of the start page, `web/src/orion.bin`, are a part of `stars.bin`, made by `scripts/orion.mjs`. The sources, as the readme of d3-celestial names them:

| Content | Source | Changes |
|---|---|---|
| Stars | XHIP: An Extended Hipparcos Compilation, Anderson E., Francis C. (2012), VizieR V/137D | Position, magnitude and B-V colour only |
| Star names and letters | Cross indexes VizieR IV/27A (Kostjuk 2002) and IV/22 (Smith 1996), and others | Stars to magnitude 5, some names left out |
| Constellation lines and names | Olaf Frohn, after the IAU constellation pages | Line ends moved to their stars, better English names |
| Messier objects | Messier Objects with Data, H. Frommert, seds.org | Some names |
| 71 other nebulae, clusters and galaxies | [OpenNGC](https://github.com/mattiaverga/OpenNGC) by Mattia Verga, from the Python package [pyongc](https://pypi.org/project/pyongc/) 1.2.2 | Position and magnitude only. Own choice of objects, own sizes and names. Seven of them have a position or magnitude set by hand, see `OWN` in the script |

The epoch is J2000. The proper motion of the stars is left out: about 1 minute of arc in 25 years for Arcturus, much less for nearly all others.

## Licence of OpenNGC

Copyright (c) 2017 Mattia Verga. The 71 objects are an adaptation of OpenNGC and have its licence: [Creative Commons Attribution-ShareAlike 4.0 International](https://creativecommons.org/licenses/by-sa/4.0/).

## Licence of d3-celestial

> Copyright (c) 2015, Olaf Frohn
> All rights reserved.
> 
> Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:
> 
> 1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.
> 
> 2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.
> 
> 3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.
> 
> THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
