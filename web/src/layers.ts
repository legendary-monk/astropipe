// Layers: what they can do, their starting values, and ready-made actions.
import type { Levels } from "./tools";

export type Point = [number, number];
/** Brightness, colour strength, and hue in degrees, as in OKLCh. */
export type Lch = [number, number, number];
export type Curves = [Point[], Point[], Point[], Point[]];
/** `at` is the colour, `spot` its place in the picture before turns and crop. */
export type Picked = {
  at: Lch; spot?: Point; noise: number; saturation: number; brightness: number; contrast: number; hue: number; warmth: number; tint: number;
  range: number; edge: number; light: number; similar?: boolean; show?: boolean;
};
export type Effect =
  | { kind: "curves"; points: Curves; keep?: boolean }
  | { kind: "levels"; points: Levels[]; out: [number, number]; keep?: boolean }
  | { kind: "hyperbolic"; amount: number; focus: number; centre: number; low: number; high: number; keep?: boolean }
  | { kind: "colour"; saturation: number; vibrance: number; hue: number; warmth: number; tint: number; calm?: boolean; only?: number }
  | ({ kind: "picked" } & Picked)
  | ({ kind: "point" } & Picked)
  | { kind: "neutral"; at: Lch; amount: number; light: number }
  | { kind: "mixer"; rows: [number, number, number][] }
  | { kind: "mono"; mix: [number, number, number]; colour: [number, number, number]; negative: boolean }
  | { kind: "gradient"; fine: number; tint_only: boolean; keep: boolean }
  | { kind: "noise"; light: number; colour: number; blotch: number }
  | { kind: "banding"; rows: number; columns: number }
  | { kind: "halo"; size: number; amount: number }
  | { kind: "detail"; fine: number; medium: number; large: number; fade: number }
  | { kind: "stars"; size: number; light: number; colour: number }
  | { kind: "nebula"; lift: number; contrast: number; colour: number; stars: number }
  | { kind: "away" }
  | { kind: "back"; light: number; faint: number; colour: number }
  | { kind: "core"; amount: number; contrast: number }
  | { kind: "spikes"; length: number; width: number; rays: number; angle: number; count: number };
/** Layers that start with a tap on the picture. */
export const PICKED: Effect["kind"][] = ["picked", "neutral", "point"];
/** Colour noise of the sky from which a stronger or brighter colour makes it grainy. Clean stacks have less than 0.002. */
export const NOISY = 0.007;
/** From a tap: the colour, its place, the noise of the sky, and how much brighter or darker a colour may be. */
export const pickedColour = (at: Lch, noise: number, light: number, spot?: Point): Picked => ({ at, noise, light, ...(spot ? { spot } : {}), saturation: 0, brightness: 0, contrast: 0, hue: 0, warmth: 0, tint: 0, range: 25, edge: 20 });
/** Below this strength a colour looks grey, and its hue is chance. */
export const isGrey = ({ at, noise }: { at: Lch; noise: number }) => at[1] < Math.max(0.021, 3 * noise);
export const neutralArea = (at: Lch): Effect => ({ kind: "neutral", at, amount: 0.8, light: 0.08 });
export type Kind = Effect["kind"];
export type Blend = "normal" | "lighten" | "darken" | "screen" | "multiply" | "overlay" | "light" | "colour";
export type Area = "all" | "stars" | "giants" | "nebula" | "sky" | "bright" | "milkyway";
/** `fill` covers the area inside the line. */
export type Stroke = { r: number; erase: boolean; fill: boolean; strength: number; soft?: number; points: Point[] };
/** A mask without strokes acts everywhere. This stroke has no points, so a mask with it acts nowhere until the user paints. */
export const NOTHING: Stroke = { r: 0.01, erase: false, fill: false, strength: 1, points: [] };
/** The circle of an edit point is a dab of the brush. */
export const circleOf = (l: Layer | undefined) => (l?.effect.kind === "point" ? l.mask.strokes[0] : undefined);
export const isPainted = (m: Mask) => m.strokes.some((s) => s.points.length);
export type Mask = { area: Area; invert: boolean; strokes: Stroke[] };
export type Layer = { name: string; on: boolean; opacity: number; blend: Blend; mask: Mask; effect: Effect };

export const BLENDS: [Blend, string][] = [
  ["normal", "Normal"], ["light", "Brightness only"], ["colour", "Colour only"], ["lighten", "Lighten"],
  ["darken", "Darken"], ["screen", "Screen"], ["multiply", "Multiply"], ["overlay", "Overlay"],
];
export const AREAS: [Area, string][] = [
  ["all", "Everywhere"], ["stars", "All stars"], ["giants", "Bright stars"],
  ["nebula", "Nebulae"], ["sky", "Empty sky"], ["bright", "Bright areas"], ["milkyway", "Milky Way"],
];

/** `from` is the lowest slider position, `unit` the number shown at 1. */
export type Field = { key: string; label: string; from?: number; to?: number; step?: number; unit?: number; help?: string };
export type Switch = { key: string; label: string };
/** A list. The value is the position in it. */
export type Pick = { key: string; label: string; items: string[] };

type Info = { label: string; help: string; start: () => Effect; picks?: Pick[]; fields?: Field[]; switches?: Switch[] };

const line = (): Point[] => [[0, 0], [1, 1]];
export const straight = (): Curves => [line(), line(), line(), line()];
const neutral = (): Levels[] => [0, 1, 2, 3].map(() => [0, 0.5, 1]);
/** Layers that change the brightness step by step. Each one is a pass of the stretch. */
export type Pass = Extract<Effect, { kind: "levels" | "curves" | "hyperbolic" }>;
export const isPass = (e: Effect): e is Pass => ["levels", "curves", "hyperbolic"].includes(e.kind);
const both = { from: -1 };
const colour = (change: Partial<Extract<Effect, { kind: "colour" }>>): Effect => ({ kind: "colour", saturation: 0, vibrance: 0, hue: 0, warmth: 0, tint: 0, calm: true, only: 0, ...change });

/** The sliders of a picked colour and of an edit point, in this order. */
const TONES: Field[] = [
  { key: "saturation", label: "Saturation", ...both }, { key: "hue", label: "Hue", from: -180, to: 180, step: 1, unit: 1 },
  { key: "brightness", label: "Brightness", ...both }, { key: "contrast", label: "Contrast", ...both },
  { key: "warmth", label: "Blue to orange", ...both }, { key: "tint", label: "Green to magenta", ...both },
];
const tones = (...order: string[]) => order.map((label) => TONES.find((f) => f.label === label)!);

export const KINDS: Record<Kind, Info> = {
  curves: { label: "Curves", help: "", start: () => ({ kind: "curves", points: straight(), keep: true }) },
  levels: { label: "Levels", help: "", start: () => ({ kind: "levels", points: neutral(), out: [0, 1], keep: true }) },
  hyperbolic: {
    label: "Hyperbolic", help: "",
    start: () => ({ kind: "hyperbolic", amount: 0, focus: 2, centre: 0, low: 0, high: 1, keep: true }),
    fields: [
      { key: "amount", label: "Strength", to: 8, unit: 1 },
      { key: "focus", label: "Gather around the centre", from: -1, to: 12, step: 0.1, unit: 1 },
      { key: "centre", label: "Brightness that gets the most contrast", step: 0.0005, unit: 255 },
      { key: "low", label: "Protect darker than", step: 0.0005, unit: 255 },
      { key: "high", label: "Protect brighter than", step: 0.0005, unit: 255 },
    ],
  },
  colour: {
    label: "Colour", help: "The brightness stays the same.",
    start: () => colour({ saturation: 0.3, vibrance: 0.3 }),
    picks: [{ key: "only", label: "Changes", items: ["All colours", "Only reds", "Only yellows", "Only greens", "Only cyans", "Only blues", "Only magentas"] }],
    switches: [{ key: "calm", label: "No stronger colours in the empty sky" }],
    fields: [
      { key: "saturation", label: "Saturation", ...both }, { key: "vibrance", label: "Pale colours", ...both },
      { key: "hue", label: "Hue shift", ...both, unit: 180 }, { key: "warmth", label: "Blue to orange", ...both }, { key: "tint", label: "Green to magenta", ...both },
    ],
  },
  picked: {
    label: "Picked colour", help: "",
    start: () => ({ kind: "picked", ...pickedColour([0.5, 0.1, 30], 0, 0.5) }),
    fields: [
      ...tones("Saturation", "Hue", "Brightness", "Contrast", "Blue to orange", "Green to magenta"),
      { key: "range", label: "Range", from: 4, to: 90, step: 1, unit: 1, help: "How many similar hues change too." },
      { key: "edge", label: "Soft edge", from: 0, to: 90, step: 1, unit: 1 },
      { key: "light", label: "Lightness width", from: 0, to: 0.5, help: "How much brighter and darker places change too." },
    ],
  },
  point: {
    label: "Edit point", help: "",
    start: () => ({ kind: "point", ...pickedColour([0.5, 0, 0], 0, 0.5) }),
    fields: tones("Brightness", "Contrast", "Saturation", "Hue", "Blue to orange", "Green to magenta"),
    switches: [{ key: "similar", label: "Only colours like the centre" }],
  },
  neutral: {
    label: "Neutral area", help: "This spot is almost grey. Only dim sky near this brightness is neutralised; nebula colour stays protected.",
    start: () => neutralArea([0.3, 0.01, 0]),
    fields: [{ key: "amount", label: "Colour to grey" }, { key: "light", label: "Lightness width", from: 0.02, to: 0.3 }],
  },
  mixer: {
    label: "Channel mixer", help: "Each new colour is a sum of the old red, green and blue.",
    start: () => ({ kind: "mixer", rows: [[1, 0, 0], [0, 1, 0], [0, 0, 1]] }),
    fields: ["Red", "Green", "Blue"].flatMap((to, i) => ["red", "green", "blue"].map((from, j) => ({ key: `rows.${i}.${j}`, label: `${to} from ${from}`, from: -1, to: 2 }))),
  },
  mono: {
    label: "Single colour", help: "Turns the brightness into shades of one colour.",
    start: () => ({ kind: "mono", mix: [0.3, 0.5, 0.2], colour: [1, 1, 1], negative: false }),
    fields: [{ key: "mix.0", label: "From red" }, { key: "mix.1", label: "From green" }, { key: "mix.2", label: "From blue" }],
    switches: [{ key: "negative", label: "Negative" }],
  },
  gradient: {
    label: "Gradient removal", help: "Makes the sky even. If a large nebula gets darker, turn on the last switch and paint over the nebula.",
    start: () => ({ kind: "gradient", fine: 0.3, tint_only: false, keep: false }),
    fields: [{ key: "fine", label: "Follow small patches", help: "High values can flatten faint nebulae." }],
    switches: [{ key: "tint_only", label: "Colour only, keep the brightness" }, { key: "keep", label: "Painted area is a nebula, keep its light" }],
  },
  noise: {
    label: "Noise reduction", help: "Stars stay sharp. The noise reduction in Base has often removed the grain already, so here the colour blotches matter most.",
    start: () => ({ kind: "noise", light: 0.4, colour: 0.6, blotch: 0.8 }),
    fields: [{ key: "light", label: "Grain" }, { key: "colour", label: "Colour noise" }, { key: "blotch", label: "Colour blotches", help: "Wide patches of false colour." }],
  },
  banding: {
    label: "Banding removal", help: "Removes stripes that come from the camera sensor. It works best below the first stretch, so a new layer goes there.",
    start: () => ({ kind: "banding", rows: 1, columns: 0 }),
    fields: [{ key: "rows", label: "Horizontal stripes" }, { key: "columns", label: "Vertical stripes" }],
  },
  halo: {
    label: "Blue halo removal", help: "Removes blue and violet rims of bright stars.",
    start: () => ({ kind: "halo", size: 0.2, amount: 1 }),
    fields: [{ key: "size", label: "Halo size" }, { key: "amount", label: "Removal" }],
  },
  detail: {
    label: "Sharpen or soften", help: "Right sharpens, left softens. Stars get no dark rings.",
    start: () => ({ kind: "detail", fine: 0.5, medium: 0.4, large: 0, fade: 0.3 }),
    fields: [
      { key: "fine", label: "Fine detail", ...both }, { key: "medium", label: "Medium structures", ...both }, { key: "large", label: "Large structures", ...both },
      { key: "fade", label: "Mostly lighter", help: "Holds back the darkening." },
    ],
  },
  stars: {
    label: "Stars", help: "Zero brightness removes the stars.",
    start: () => ({ kind: "stars", size: 0.5, light: 1, colour: 0 }),
    fields: [
      { key: "size", label: "Shrink" }, { key: "light", label: "Brightness" },
      { key: "colour", label: "Colour", help: "Fills white centres with the colour of the rim." },
    ],
  },
  nebula: {
    label: "Nebula", help: "Takes the stars away, works on the nebula alone, then puts the stars back.",
    start: () => ({ kind: "nebula", lift: 0.5, contrast: 0.4, colour: 0.4, stars: 0.8 }),
    fields: [
      { key: "lift", label: "Lift faint parts" }, { key: "contrast", label: "Contrast" }, { key: "colour", label: "Colour" },
      { key: "stars", label: "Star brightness", help: "Zero shows the nebula without stars." },
    ],
  },
  away: {
    label: "Stars away", help: "Every layer above works without stars, until \"Stars back\". Hide \"Stars back\" to see the picture without stars.",
    start: () => ({ kind: "away" }),
  },
  back: {
    label: "Stars back", help: "Adds the stars that \"Stars away\" has kept. New layers go below this one, so they do not change the stars.",
    start: () => ({ kind: "back", light: 1, faint: 0, colour: 0 }),
    fields: [
      { key: "light", label: "Brightness", to: 2 }, { key: "faint", label: "Hold back faint stars" }, { key: "colour", label: "Colour", ...both },
    ],
  },
  core: {
    label: "Bright core", help: "Brings back the structure in a core that looks burnt out.",
    start: () => ({ kind: "core", amount: 0.6, contrast: 0.5 }),
    fields: [{ key: "amount", label: "Hold back the light" }, { key: "contrast", label: "Structure" }],
  },
  spikes: {
    label: "Star spikes", help: "Decoration: these rays are drawn, not photographed.",
    start: () => ({ kind: "spikes", length: 0.25, width: 0.3, rays: 4, angle: 0, count: 0.2 }),
    fields: [
      { key: "length", label: "Length" }, { key: "width", label: "Width" }, { key: "rays", label: "Rays", from: 2, to: 8, step: 2, unit: 1 },
      { key: "angle", label: "Angle", to: 0.5, unit: 180 }, { key: "count", label: "Number of stars", help: "Starts with the brightest." },
    ],
  },
};

// ---------------------------------------------------------------------------------- curves

/** Points of an arcsinh curve, evenly spaced in brightness. */
export function arcsinh(k: number): Point[] {
  const top = Math.asinh(k);
  return Array.from({ length: 9 }, (_, i) => [i === 8 ? 1 : Math.sinh((i / 8) * top) / k, i / 8]);
}

export const CURVES: [string, Point[]][] = [
  ["Straight line", line()],
  ["Darker", [[0, 0], [0.5, 0.38], [1, 1]]],
  ["Lighter", [[0, 0], [0.5, 0.62], [1, 1]]],
  ["Medium contrast", [[0, 0], [0.25, 0.2], [0.75, 0.8], [1, 1]]],
  ["Strong contrast", [[0, 0], [0.25, 0.14], [0.75, 0.86], [1, 1]]],
  ["Negative", [[0, 1], [1, 0]]],
  ...[10, 30, 100, 300, 1000].map((k): [string, Point[]] => [`Arcsinh ${k}`, arcsinh(k)]),
];

// --------------------------------------------------------------------------------- actions

/** A new layer that covers the whole picture. */
export function layer(effect: Effect, name = KINDS[effect.kind].label, rest: Partial<Omit<Layer, "mask">> & { area?: Area; invert?: boolean } = {}): Layer {
  const { area = "all", invert = false, ...own } = rest;
  return { name, on: true, opacity: 1, blend: "normal", mask: { area, invert, strokes: [] }, effect, ...own };
}

/** Position for a new layer on top. It stays below the last "Stars back", so that the stars do not change. */
export const topOf = (layers: Layer[]) => {
  const back = layers.map((l) => l.effect.kind).lastIndexOf("back");
  return back < 0 ? layers.length : back;
};

const all = (points: Point[]): Effect => ({ kind: "curves", points: [points, line(), line(), line()] });

/** Takes the haze away beside the Milky Way, and gives its faint light more contrast. The stars show where it is. */
export function milkyWay(sky: number): Layer[] {
  const s = Math.min(sky, 0.3), beside = { area: "milkyway", invert: true } as const;
  return [
    layer(KINDS.away.start()),
    layer({ ...all([[0, 0], [0.85 * s, 0.85 * s], [s, 0.93 * s], [s + 0.19, s + 0.005], [0.7, 0.5], [1, 1]]), keep: true } as Effect, "Haze beside the Milky Way", beside),
    layer(colour({ saturation: -0.7, calm: false }), "Grey sky beside it", beside),
    layer({ ...all([[0, 0], [s, 0.5 * s], [s + 0.025, s + 0.025], [s + 0.09, s + 0.17], [0.6, 0.68], [1, 1]]), keep: true } as Effect, "Milky Way contrast"),
    layer(KINDS.back.start()),
  ];
}

/** Each action adds ordinary layers, so every step stays open to change. A number is the width of
 *  a black border. `sky` is the brightness of the empty sky. */
export const ACTIONS: { group: string; items: [string, (sky: number) => Layer[] | number][] }[] = [
  { group: "Gradients", items: [
    ["Colour gradient removal", () => [layer({ kind: "gradient", fine: 1, tint_only: true, keep: false }, "Colour gradient")]],
    ["Light pollution removal", () => [layer({ kind: "gradient", fine: 0.3, tint_only: false, keep: false }, "Light pollution")]],
    ["Strong light pollution removal", () => [
      layer({ kind: "gradient", fine: 1, tint_only: false, keep: false }, "Light pollution"),
      layer(all([[0, 0], [0.12, 0.08], [0.4, 0.4], [1, 1]]), "Darker sky", { area: "sky", blend: "light" }),
    ]],
  ] },
  { group: "Colour", items: [
    ["Stronger colours", () => [layer(colour({ saturation: 0.35, vibrance: 0.4 }), "Stronger colours")]],
    ["Stronger red nebulae", () => [layer(colour({ saturation: 0.6, only: 1 }), "Stronger reds")]],
    ["Stronger blue", () => [layer(colour({ saturation: 0.6, only: 5 }), "Stronger blues")]],
    ["Warmer", () => [layer(colour({ warmth: 0.35 }), "Warmer")]],
    ["Cooler", () => [layer(colour({ warmth: -0.35 }), "Cooler")]],
    ["Grey sky", () => [layer(colour({ saturation: -0.9 }), "Grey sky", { area: "sky" })]],
  ] },
  { group: "Noise and banding", items: [
    ["Noise and colour blotch reduction", () => [layer({ kind: "noise", light: 0.65, colour: 1, blotch: 0.8 }, "Noise and blotches")]],
    ["Horizontal banding reduction", () => [layer({ kind: "banding", rows: 1, columns: 0 }, "Horizontal banding")]],
    ["Vertical banding reduction", () => [layer({ kind: "banding", rows: 0, columns: 1 }, "Vertical banding")]],
  ] },
  { group: "Milky Way", items: [["Isolate the Milky Way", milkyWay]] },
  { group: "Nebulae and galaxies", items: [
    ["Edit without the stars", () => [layer(KINDS.away.start()), layer(KINDS.back.start())]],
    ["Deep nebula, stars apart", (sky) => [
      layer(KINDS.away.start()),
      layer({ ...all([[0, 0], [sky, 0.45 * sky], [sky + 0.19, sky + 0.22], [0.7, 0.76], [1, 1]]), keep: true } as Effect, "Nebula stretch"),
      layer({ kind: "core", amount: 0.7, contrast: 0.4 }),
      layer({ kind: "detail", fine: 0.1, medium: 0.25, large: 0.25, fade: 0.3 }, "Local contrast"),
      layer(colour({ saturation: 0.05, vibrance: 0.25 }), "Nebula colour"),
      layer({ kind: "back", light: 0.9, faint: 0.35, colour: 0.15 }),
    ]],
    ["Local contrast", () => [layer({ kind: "detail", fine: 0.1, medium: 0.25, large: 0.4, fade: 0.3 }, "Local contrast")]],
    ["Sharpen, mostly lighter", () => [layer({ kind: "detail", fine: 0.6, medium: 0.4, large: 0, fade: 0.7 }, "Sharpen")]],
    ["Lighten nebulae, dim stars", () => [layer({ kind: "nebula", lift: 0.6, contrast: 0.1, colour: 0.2, stars: 0.6 }, "Lighter nebulae")]],
    ["Enhance nebulae, reduce stars", () => [
      layer({ kind: "nebula", lift: 0.6, contrast: 0.5, colour: 0.5, stars: 0.9 }, "Nebula detail and colour"),
      layer({ kind: "stars", size: 0.6, light: 0.85, colour: 0 }, "Smaller stars"),
    ]],
    ["Remove the stars", () => [layer({ kind: "stars", size: 0, light: 0, colour: 0 }, "No stars")]],
    ["Protect a bright core", () => [layer({ kind: "core", amount: 0.7, contrast: 0.6 }, "Bright core")]],
  ] },
  { group: "Stars", items: [
    ["Make stars smaller", () => [layer({ kind: "stars", size: 0.6, light: 1, colour: 0 }, "Smaller stars")]],
    ["Increase star colour", () => [layer({ kind: "stars", size: 0, light: 1, colour: 0.7 }, "Star colour")]],
    ["Adjust bright stars", () => [layer({ kind: "stars", size: 0.8, light: 0.75, colour: 0.3 }, "Bright stars", { area: "giants" })]],
    ["Remove blue halos", () => [layer({ kind: "halo", size: 0.7, amount: 1 }, "Blue halos")]],
  ] },
  { group: "False colour", items: [
    ["Hydrogen (Ha) false colour", () => [layer({ kind: "mono", mix: [1, 0, 0], colour: [1, 0.16, 0.12], negative: false }, "Hydrogen red")]],
    ["Oxygen (OIII) false colour", () => [layer({ kind: "mono", mix: [0, 0.5, 0.5], colour: [0.1, 0.75, 0.8], negative: false }, "Oxygen teal")]],
    ["Green from red and blue", () => [layer({ kind: "mixer", rows: [[1, 0, 0], [0.5, 0, 0.5], [0, 0, 1]] }, "New green")]],
    ["Black and white", () => [layer({ kind: "mono", mix: [0.3, 0.5, 0.2], colour: [1, 1, 1], negative: false }, "Black and white")]],
    ["Negative black and white", () => [layer({ kind: "mono", mix: [0.3, 0.5, 0.2], colour: [1, 1, 1], negative: true }, "Negative")]],
  ] },
  { group: "Spikes and border", items: [
    ["Star spikes", () => [layer({ kind: "spikes", length: 0.5, width: 0.45, rays: 4, angle: 0, count: 0.35 })]],
    ["Black border with thin line", () => 0.3],
  ] },
];
