# Data of the star map

`stars.bin`, `deep.bin` and `chart.json` come from the npm package [d3-celestial](https://www.npmjs.com/package/d3-celestial) 0.7.35 by Olaf Frohn. `scripts/sky-data.mjs` makes them. The stars of the start page, `web/src/orion.bin`, are a part of `stars.bin`, made by `scripts/orion.mjs`. Its readme names these sources:

| Content | Source | Changes |
|---|---|---|
| Stars | XHIP: An Extended Hipparcos Compilation, Anderson E., Francis C. (2012), VizieR V/137D | Position and magnitude only |
| Star names and letters | Cross indexes VizieR IV/27A (Kostjuk 2002) and IV/22 (Smith 1996), and others | Stars to magnitude 5, some names left out |
| Constellation lines and names | Olaf Frohn, after the IAU constellation pages | Line ends moved to their stars, better English names |
| Messier objects | Messier Objects with Data, H. Frommert, seds.org | Some names |
| Positions and magnitudes of 70 other objects | Saguaro Astronomy Club Database 8.1, "released for private use of anyone who wishes to use this database" | Own choice of objects, own sizes and names |

The epoch is J2000. The proper motion of the stars is left out: about 1 minute of arc in 25 years for Arcturus, much less for nearly all others.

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