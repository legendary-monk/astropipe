// Makes the stars of the start page, web/src/orion.bin, from the star map file stars.bin.
//
//   node scripts/orion.mjs
//
// Five bytes for each star, brightest first: degrees east and north of the Orion Nebula in the plane of
// the picture as 16-bit thousandths, little-endian, then the magnitude in steps of 0.05 from -1.5.
// Source and licence: core/src/starmap/data/NOTICE.md
import { readFileSync, writeFileSync } from "node:fs";

const FIRST = -1.5, STEP = 0.05, RAD = Math.PI / 180;
const [ra0, dec0] = [83.82 * RAD, -5.39 * RAD];
const from = readFileSync(new URL("../core/src/starmap/data/stars.bin", import.meta.url));
const steps = from.readUInt16LE(0), out = [];
let at = 2 + 2 * steps;
for (let step = 0; step < steps; step++) {
  for (let n = from.readUInt16LE(2 + 2 * step); n--; at += 6) {
    const angle = (i) => (from.readUIntLE(i, 3) / 2 ** 24) * 2 * Math.PI;
    const turn = angle(at) - ra0, up = angle(at + 3), dec = up > Math.PI ? up - 2 * Math.PI : up;
    const near = Math.sin(dec0) * Math.sin(dec) + Math.cos(dec0) * Math.cos(dec) * Math.cos(turn);
    if (near < 0.8) continue;
    const east = (Math.cos(dec) * Math.sin(turn)) / near / RAD;
    const north = (Math.cos(dec0) * Math.sin(dec) - Math.sin(dec0) * Math.cos(dec) * Math.cos(turn)) / near / RAD;
    if (Math.hypot(east - 0.5, north - 5) > 15) continue;
    const star = Buffer.alloc(5);
    star.writeInt16LE(Math.round(east * 1000), 0);
    star.writeInt16LE(Math.round(north * 1000), 2);
    star[4] = Math.round((FIRST + step * STEP + 1.5) / STEP);
    out.push(star);
  }
}
writeFileSync(new URL("../web/src/orion.bin", import.meta.url), Buffer.concat(out));
console.log(`${out.length} stars`);
