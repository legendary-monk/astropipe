// Makes the star map files in core/src/starmap/data from the npm package d3-celestial and from the
// OpenNGC catalogue in the Python package pyongc.
//
//   npm pack d3-celestial@0.7.35 && tar -xzf d3-celestial-0.7.35.tgz
//   pip download --no-deps --no-binary :all: pyongc==1.2.2 && tar -xzf pyongc-1.2.2.tar.gz
//   node scripts/sky-data.mjs package/data pyongc-1.2.2/database
//
// Star files: 16-bit number of magnitude steps, 16-bit number of stars in each step of 0.05 from
// -1.5, then right ascension and declination of each star as 24-bit parts of a turn. All numbers are
// little-endian. `colours.bin` holds one byte per star of `stars.bin`. Sources and licence: core/src/starmap/data/NOTICE.md
import { readFileSync, writeFileSync } from "node:fs";

const [from, open] = process.argv.slice(2);
if (!open) throw new Error("Usage: node scripts/sky-data.mjs D3_CELESTIAL_FOLDER OPENNGC_FOLDER");
const read = (name) => JSON.parse(readFileSync(`${from}/${name}.json`, "utf8"));
const to = new URL("../core/src/starmap/data/", import.meta.url);
const turn = (deg) => ((deg % 360) + 360) % 360;
const round = (v) => +v.toFixed(3);

// ------------------------------------------------------------------------------------ stars
/** The browser loads fainter stars only for small fields. */
const SPLIT = 8;
const FIRST = -1.5, STEP = 0.05;
const stars = read("stars.14").features.map(({ id, properties: { mag, bv }, geometry: { coordinates: [ra, dec] } }) => ({ id: String(id), mag, bv: parseFloat(bv), ra: turn(ra), dec }));
stars.sort((a, b) => a.mag - b.mag);

function pack(list) {
  const step = (s) => Math.round((s.mag - FIRST) / STEP);
  const counts = new Uint16Array(step(list.at(-1)) + 1);
  list.forEach((s) => counts[step(s)]++);
  const out = Buffer.alloc(2 + 2 * counts.length + 6 * list.length);
  out.writeUInt16LE(counts.length, 0);
  counts.forEach((n, i) => out.writeUInt16LE(n, 2 + 2 * i));
  const whole = (deg) => Math.round((deg / 360) * 2 ** 24) & 0xffffff;
  list.forEach((s, i) => {
    out.writeUIntLE(whole(s.ra), 2 + 2 * counts.length + 6 * i, 3);
    out.writeUIntLE(whole(s.dec), 5 + 2 * counts.length + 6 * i, 3);
  });
  return out;
}
writeFileSync(new URL("stars.bin", to), pack(stars.filter((s) => s.mag < SPLIT)));
// B-V colour of the same stars in the same order: one byte each, 0.01 per step from -0.5. Zero is unknown.
writeFileSync(new URL("colours.bin", to), Buffer.from(stars.filter((s) => s.mag < SPLIT).map(({ bv }) => (Number.isFinite(bv) ? Math.min(255, Math.max(1, Math.round((bv + 0.5) * 100) + 1)) : 0))));
writeFileSync(new URL("deep.bin", to), pack(stars.filter((s) => s.mag >= SPLIT)));

// ------------------------------------------------------------------------------ constellations
/** Better English names than the source has. */
const ENGLISH = {
  Aqr: "Water Bearer", Cam: "Giraffe", Cap: "Sea Goat", Cha: "Chameleon", Cir: "Compasses", Eri: "River", Hyi: "Water Snake",
  Lyr: "Lyre", Men: "Table Mountain", Nor: "Carpenter's Square", Oph: "Serpent Bearer", Pup: "Stern", Pyx: "Mariner's Compass",
  Tuc: "Toucan", UMa: "Great Bear", UMi: "Little Bear",
};
const LATIN = { CrA: "Corona Australis" };
const bright = stars.filter((s) => s.mag < 6.5);
const apart = (a, b) => Math.hypot((((a[0] - b[0] + 540) % 360) - 180) * Math.cos((a[1] * Math.PI) / 180), a[1] - b[1]);
/** Lines end exactly at their stars. */
const snap = (p, id) => {
  const near = bright.map((s) => [apart([s.ra, s.dec], p), s]).sort((a, b) => a[0] - b[0])[0];
  if (near[0] > 0.05) console.log(`${id}: no star at ${p}, nearest at ${near[0].toFixed(2)} degrees (${near[1].id})`);
  return near[0] > 0.05 ? [round(turn(p[0])), round(p[1])] : [round(near[1].ra), round(near[1].dec)];
};
const names = read("constellations").features;
const constellations = read("constellations.lines").features.map(({ id, geometry }, i) => {
  const { properties: p, geometry: { coordinates: [ra, dec] } } = names[i];
  if (names[i].id !== id) throw new Error(`The order of ${id} differs`);
  return [id, LATIN[id] ?? p.name, ENGLISH[id] ?? p.en, +p.rank, turn(ra), dec, geometry.coordinates.map((l) => l.flatMap((q) => snap(q, id)))];
});

// ------------------------------------------------------------------------------- named stars
/** Stars that have the name of a brighter one, or a name that few people use for them. */
const NOT = new Set(["Atik:ζ", "Markab:κ1", "Alnair:ζ", "Muhlifain:γ", "Navi:γ", "The Ruby Star:", "Rijl al Awwa:μ"]);
const FAINTEST = 5;
const labels = read("starnames");
const seen = new Set();
const named = [];
for (const s of stars.filter((s) => s.mag <= FAINTEST)) {
  const n = labels[s.id];
  if (!n) continue;
  const letter = n.bayer && n.c && !/[A-Za-z]|undefined/.test(n.bayer) ? `${n.bayer} ${n.c}` : "";
  const name = n.name && !seen.has(n.name) && !NOT.has(`${n.name}:${n.bayer}`) ? n.name : "";
  if (name) seen.add(name);
  if (name || letter) named.push([name, letter, round(s.ra), round(s.dec), s.mag]);
}

// ------------------------------------------------------------------------------ deep-sky objects
/** Showpieces outside the Messier list, chosen by hand: name, kind, and size in minutes of arc. */
const MORE = {
  "NGC 104": ["47 Tucanae", "globular", 31], "NGC 253": ["Sculptor Galaxy", "galaxy", 28, 7], "NGC 281": ["Pacman Nebula", "nebula", 35, 30],
  "NGC 292": ["Small Magellanic Cloud", "galaxy", 320, 185], "NGC 300": ["", "galaxy", 22, 16], "NGC 457": ["", "cluster", 13],
  "NGC 752": ["", "cluster", 50], "NGC 869": ["Double Cluster", "cluster", 30], "NGC 884": ["", "cluster", 30], "NGC 1365": ["", "galaxy", 11, 6],
  "NGC 1499": ["California Nebula", "nebula", 145, 40], "NGC 1977": ["Running Man Nebula", "nebula", 40, 25], "NGC 2024": ["Flame Nebula", "nebula", 30],
  "NGC 2070": ["Tarantula Nebula", "nebula", 40, 25], "NGC 2238": ["Rosette Nebula", "nebula", 80, 60], "NGC 2264": ["Cone Nebula", "nebula", 20],
  "NGC 2392": ["Eskimo Nebula", "planetary", 0.8], "NGC 2403": ["", "galaxy", 22, 12], "NGC 2516": ["", "cluster", 30], "NGC 3114": ["", "cluster", 35],
  "NGC 3372": ["Carina Nebula", "nebula", 120], "NGC 3532": ["", "cluster", 55], "NGC 3628": ["", "galaxy", 15, 4], "NGC 3766": ["Pearl Cluster", "cluster", 12],
  "NGC 4631": ["Whale Galaxy", "galaxy", 15, 3], "NGC 4755": ["Jewel Box", "cluster", 10],
  "NGC 4945": ["", "galaxy", 20, 4], "NGC 5128": ["Centaurus A", "galaxy", 26, 20], "NGC 5139": ["Omega Centauri", "globular", 36],
  "NGC 6231": ["", "cluster", 15], "NGC 6334": ["Cat's Paw Nebula", "nebula", 35, 20], "NGC 6357": ["Lobster Nebula", "nebula", 40, 30],
  "NGC 6397": ["", "globular", 26], "NGC 6543": ["Cat's Eye Nebula", "planetary", 0.4], "NGC 6744": ["", "galaxy", 20, 13], "NGC 6752": ["", "globular", 20],
  "NGC 6888": ["Crescent Nebula", "nebula", 18, 12], "NGC 6946": ["Fireworks Galaxy", "galaxy", 11], "NGC 6960": ["Veil Nebula", "remnant", 70, 6],
  "NGC 6992": ["East Veil Nebula", "remnant", 60, 8], "NGC 7000": ["North America Nebula", "nebula", 120, 100], "NGC 7023": ["Iris Nebula", "nebula", 18],
  "NGC 7293": ["Helix Nebula", "planetary", 16], "NGC 7331": ["", "galaxy", 10, 4], "NGC 7380": ["Wizard Nebula", "nebula", 25], "NGC 7635": ["Bubble Nebula", "nebula", 15, 8],
  "NGC 7789": ["Caroline's Rose", "cluster", 16], "IC 342": ["", "galaxy", 21], "IC 405": ["Flaming Star Nebula", "nebula", 37, 19], "IC 443": ["Jellyfish Nebula", "remnant", 50, 40],
  "IC 1318": ["Gamma Cygni Nebula", "nebula", 180], "IC 1396": ["Elephant's Trunk Nebula", "nebula", 170, 140], "IC 1805": ["Heart Nebula", "nebula", 60],
  "IC 1848": ["Soul Nebula", "nebula", 60, 30], "NGC 1909": ["Witch Head Nebula", "nebula", 180, 60], "IC 2177": ["Seagull Nebula", "nebula", 120, 40],
  "IC 2391": ["", "cluster", 50], "IC 2602": ["Southern Pleiades", "cluster", 50], "IC 2944": ["Running Chicken Nebula", "nebula", 75, 50],
  "IC 4604": ["Rho Ophiuchi Nebula", "nebula", 60, 25], "IC 4628": ["Prawn Nebula", "nebula", 90, 60], "IC 4665": ["", "cluster", 45], "IC 5070": ["Pelican Nebula", "nebula", 60, 50],
  "IC 5146": ["Cocoon Nebula", "nebula", 12], "B 33": ["Horsehead Nebula", "dark", 6, 4], "C 41": ["Hyades", "cluster", 330], "C 99": ["Coalsack", "dark", 400, 300],
  "Cr 39": ["Alpha Persei Cluster", "cluster", 185], "Cr 256": ["Coma Star Cluster", "cluster", 275], "Cr 399": ["Coathanger", "cluster", 60],
  "PGC 17223": ["Large Magellanic Cloud", "galaxy", 645, 550],
};
/** Names on a map, not numbers of catalogues that nobody knows. */
const SHOWN = { "C 41": "Mel 25", "C 99": "", "Cr 39": "Mel 20", "Cr 256": "Mel 111", "PGC 17223": "LMC", "NGC 292": "SMC", "NGC 2238": "NGC 2237", "NGC 1909": "IC 2118" };
/** Common names, or better ones than the source has. */
const MESSIER = {
  M7: "Ptolemy's Cluster", M13: "Hercules Cluster", M24: "Sagittarius Star Cloud", M31: "Andromeda Galaxy", M33: "Triangulum Galaxy", M44: "Beehive Cluster",
  M51: "Whirlpool Galaxy", M64: "Black Eye Galaxy", M73: "", M77: "", M81: "Bode's Galaxy", M83: "Southern Pinwheel", M94: "", M101: "Pinwheel Galaxy",
  M102: "Spindle Galaxy", M104: "Sombrero Galaxy",
};
const KINDS = { pos: "stars",  snr: "remnant", gc: "globular", oc: "cluster", pn: "planetary", dn: "dark" };
const kind = (t) => KINDS[t] ?? (["bn", "en", "sfr", "rn"].includes(t) ? "nebula" : ["g", "s", "s0", "sd", "i", "e", "gg"].includes(t) ? "galaxy" : t);
const magnitude = (m) => (+m > -2 && +m < 20 ? +m : null);
const objects = read("messier").features.map(({ id, properties: p, geometry: { coordinates: [ra, dec] } }) => {
  const size = String(p.dim).split("x").map(Number);
  return [id, MESSIER[id] ?? p.alt, kind(p.type), round(turn(ra)), round(dec), size[0], size[1] ?? size[0], magnitude(p.mag)];
});
/** Names in OpenNGC that differ from ours. */
const OPEN = { "B 33": "B033", "C 41": "C041", "C 99": "C099", "Cr 256": "Mel111", "Cr 399": "Cl399", "PGC 17223": "ESO056-115" };
/** Set by hand: right ascension, declination and magnitude, where OpenNGC has none or means something else. */
const OWN = {
  // Not in OpenNGC. The middle of its bright stars.
  "Cr 39": { at: [51.6, 49], mag: 1.2 },
  // OpenNGC has a point near the edge. This is the crossing with the middle line of the Milky Way.
  "C 99": { at: [192.86, -62.87] },
  // The magnitude in OpenNGC is the one of the star Gamma Cygni.
  "IC 1318": { mag: null },
  // No magnitude in OpenNGC.
  "C 41": { mag: 0.5 }, "Cr 256": { mag: 1.8 }, "IC 2602": { mag: 1.9 }, "NGC 4755": { mag: 4.2 },
};
const all = new Map();
for (const file of ["NGC.csv", "addendum.csv"]) {
  const [head, ...lines] = readFileSync(`${open}/${file}`, "utf8").trim().split(/\r?\n/).map((l) => l.split(";"));
  for (const l of lines) all.set(l[0], Object.fromEntries(head.map((h, i) => [h, l[i]])));
}
/** Hours or degrees with minutes and seconds. */
const parts = (t) => { const [a, b, c] = t.replace(/^[+-]/, "").split(":").map(Number); return (t[0] === "-" ? -1 : 1) * (a + b / 60 + c / 3600); };
for (const [id, [name, type, width, height = width]] of Object.entries(MORE)) {
  const own = OWN[id] ?? {};
  const f = all.get(OPEN[id] ?? id.replace(/ (\d+)$/, (_, n) => n.padStart(4, "0")));
  if (!f && !own.at) throw new Error(`${id} is not in OpenNGC`);
  const [ra, dec] = own.at ?? [parts(f.RA) * 15, parts(f.Dec)];
  // Some rows have a wrong value in one of the two colours, always the fainter one.
  const listed = f ? [f["B-Mag"], f["V-Mag"]].filter(Boolean).map(Number) : [];
  const mag = own.mag !== undefined ? own.mag : listed.length ? Math.min(...listed) : null;
  objects.push([SHOWN[id] ?? id, name, type, round(turn(ra)), round(dec), width, height, type === "dark" ? null : mag]);
}
const text = (list) => `[\n${list.map((r) => JSON.stringify(r)).join(",\n")}\n]`;
writeFileSync(new URL("chart.json", to), `{"constellations":${text(constellations)},\n"stars":${text(named)},\n"objects":${text(objects)}}\n`);
console.log(`${stars.length} stars, ${named.length} with a name or letter, ${constellations.length} constellations, ${objects.length} objects`);
