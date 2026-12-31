// The base settings below the layers: names, groups, starting values and looks.
import type { Layer } from "./layers";

/** Black point, midtone, white point. */
export type Levels = [number, number, number];
export type Look = {
  stretch: number; background: number;
  /** Closer measurement of the glow around the Milky Way. */
  haze: number;
  colour: number; noise: number; stars: number; starlight: number;
  corners: number; sky: number; cores: number; detail: number; warmth: number; green: number;
  /** Brightness of the landscape. */
  land: number;
  /** Strength of the sharpening with the measured star shape. */
  deblur: number;
  /** Soft light around bright stars. */
  glow: number;
  /** Dark as recorded, without the automatic brightness curve. */
  linear: boolean;
  /** From bottom to top. */
  layers: Layer[];
  turn: number;
  /** Small turn to the right in degrees, after the quarter turns. */
  tilt: number;
  /** Left, top, right, bottom from 0 to 1. */
  crop: [number, number, number, number];
  /** Width of the black border. */
  frame: number;
};
export type Slider = Exclude<keyof Look, "turn" | "tilt" | "crop" | "linear" | "layers">;

export const AUTO: Look = {
  stretch: 0.5, background: 1, haze: 1, colour: 0.5, noise: 0.5, stars: 0.5, starlight: 1.5, corners: 0, sky: 0.5,
  cores: 0, detail: 0, warmth: 0.5, green: 0.8, land: 0.5, deblur: 0, glow: 0, linear: false, layers: [], turn: 0, tilt: 0, crop: [0, 0, 1, 1], frame: 0,
};

/** These tools need the automatic brightness curve. */
export const NEED_CURVE: Slider[] = ["stretch", "cores", "detail", "sky", "colour", "stars", "starlight", "land"];

/** `middle`: the slider changes nothing at its centre, so its value runs from -50 to 50. `to`: its end, usually 1. */
export type Tool = { key: Slider; label: string; help: string; middle?: boolean; to?: number };

export const GROUPS: { label: string; tools: Tool[] }[] = [
  { label: "Sky", tools: [
    { key: "background", label: "Light pollution removal", help: "Makes an uneven glow level." },
    { key: "haze", label: "Haze removal", help: "Takes away the grey and coloured patches that the lens and town light leave. The star map protects the Milky Way." },
    { key: "corners", label: "Dark corner repair", help: "Replaces flat frames. The app offers it only when the darkness looks like that of a lens." },
    { key: "sky", label: "Sky darkness", help: "Deepens the background. Too much hides faint nebulae.", middle: true },
    { key: "noise", label: "Noise reduction", help: "Cleans the sky and leaves the stars sharp. The middle is enough for most pictures." },
    { key: "deblur", label: "Deblur", help: "Makes stars smaller and rounder, from their measured shape. Nothing is invented." },
  ] },
  { label: "Light", tools: [
    { key: "stretch", label: "Faint detail", help: "Lifts dim nebulae out of the dark." },
    { key: "cores", label: "Bright cores", help: "Holds back burnt-out centres, such as the Orion Nebula." },
    { key: "detail", label: "Nebula contrast", help: "Strengthens clouds and dust. Stars stay as they are." },
  ] },
  { label: "Colour", tools: [
    { key: "colour", label: "Colour strength", help: "The sky itself stays neutral." },
    { key: "warmth", label: "Warmth", help: "Left is blue, right is orange.", middle: true },
    { key: "green", label: "Green removal", help: "Almost nothing in the night sky is green." },
  ] },
  { label: "Stars", tools: [
    { key: "stars", label: "Star size", help: "Smaller stars let a nebula stand out." },
    { key: "starlight", label: "Star brightness", help: "Zero removes the stars, and 100 keeps them as recorded. Above 100, faint stars become brighter and the sky stays dark.", to: 2 },
    { key: "glow", label: "Star glow", help: "Decoration: a soft halo around the brightest stars, like a diffusion filter. It is not in the data." },
  ] },
  { label: "Landscape", tools: [
    { key: "land", label: "Landscape brightness", help: "Zero is a dark outline. The sky does not change." },
  ] },
];

export const LOOKS: { label: string; help: string; change: Partial<Look> }[] = [
  { label: "Automatic", help: "A natural result for any picture", change: {} },
  { label: "Nebula", help: "Small stars, strong clouds, protected cores", change: { stretch: 0.7, cores: 0.5, detail: 0.6, colour: 0.65, stars: 0.2, starlight: 0.8, sky: 0.65 } },
  { label: "Milky Way", help: "Soft contrast in star clouds and dust", change: { stretch: 0.65, detail: 0.8, colour: 0.6, warmth: 0.56, stars: 0.35, sky: 0.6 } },
  { label: "Star field", help: "Dark sky and coloured stars", change: { stretch: 0.35, colour: 0.75, stars: 0.6, starlight: 1.8, sky: 0.7 } },
  { label: "As recorded", help: "No automatic change. You stretch it by hand", change: { linear: true } },
];
