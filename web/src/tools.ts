// The editing tools: names, groups, starting values and looks.
import { arcsinh, layer, straight } from "./layers";
import type { Curves, Layer } from "./layers";

export type Levels = [number, number, number];
export type Look = {
  stretch: number; background: number; colour: number; noise: number; stars: number; starlight: number;
  corners: number; sky: number; cores: number; detail: number; warmth: number; green: number;
  /** Black point, midtone, white point: for all colours, then red, green, blue. */
  levels: Levels[];
  /** Dark as recorded, without the automatic brightness curve. */
  linear: boolean;
  /** From bottom to top. */
  layers: Layer[];
  turn: number;
  /** Left, top, right, bottom from 0 to 1. */
  crop: [number, number, number, number];
  /** Width of the black border. */
  frame: number;
};
export type Slider = Exclude<keyof Look, "turn" | "crop" | "levels" | "linear" | "layers">;

export const AUTO: Look = {
  stretch: 0.5, background: 1, colour: 0.5, noise: 0.5, stars: 0.5, starlight: 1, corners: 0, sky: 0.5,
  cores: 0, detail: 0, warmth: 0.5, green: 0.8, levels: [[0, 0.5, 1], [0, 0.5, 1], [0, 0.5, 1], [0, 0.5, 1]], linear: false, layers: [], turn: 0, crop: [0, 0, 1, 1], frame: 0,
};

/** These tools need the automatic brightness curve. */
export const NEED_CURVE: Slider[] = ["stretch", "cores", "detail", "sky", "colour", "stars", "starlight"];

/** `middle`: the slider changes nothing at its centre, so its value runs from -50 to 50. */
export type Tool = { key: Slider; label: string; help: string; middle?: boolean };

export const GROUPS: { id: string; label: string; tools: Tool[] }[] = [
  { id: "looks", label: "Looks", tools: [] },
  { id: "histogram", label: "Histogram", tools: [] },
  { id: "sky", label: "Sky", tools: [
    { key: "background", label: "Light pollution removal", help: "Makes an uneven glow level." },
    { key: "corners", label: "Dark corner repair", help: "Replaces flat frames. Starts at 0 when a large nebula fills the centre." },
    { key: "sky", label: "Sky darkness", help: "Deepens the background. Too much hides faint nebulae.", middle: true },
    { key: "noise", label: "Noise reduction", help: "Cleans the sky and leaves the stars sharp." },
  ] },
  { id: "light", label: "Light", tools: [
    { key: "stretch", label: "Faint detail", help: "Lifts dim nebulae out of the dark." },
    { key: "cores", label: "Bright cores", help: "Holds back burnt-out centres, such as the Orion Nebula." },
    { key: "detail", label: "Nebula contrast", help: "Strengthens clouds and dust. Stars stay as they are." },
  ] },
  { id: "colour", label: "Colour", tools: [
    { key: "colour", label: "Colour strength", help: "The sky itself stays neutral." },
    { key: "warmth", label: "Warmth", help: "Left is blue, right is orange.", middle: true },
    { key: "green", label: "Green removal", help: "Almost nothing in the night sky is green." },
  ] },
  { id: "stars", label: "Stars", tools: [
    { key: "stars", label: "Star size", help: "Smaller stars let a nebula stand out." },
    { key: "starlight", label: "Star brightness", help: "Zero removes the stars." },
  ] },
  { id: "layers", label: "Layers", tools: [] },
  { id: "frame", label: "Crop", tools: [
    { key: "frame", label: "Black border", help: "Adds a border with a thin line. It is shown when you open another tool." },
  ] },
];

export const LOOKS: { label: string; help: string; change: Partial<Look> }[] = [
  { label: "Automatic", help: "A natural result for any picture", change: {} },
  { label: "Nebula", help: "Small stars, strong clouds, protected cores", change: { stretch: 0.7, cores: 0.5, detail: 0.6, colour: 0.65, stars: 0.2, starlight: 0.8, sky: 0.65 } },
  { label: "Milky Way", help: "Soft contrast in star clouds and dust", change: { stretch: 0.65, detail: 0.8, colour: 0.6, warmth: 0.56, stars: 0.35, sky: 0.6 } },
  { label: "Star field", help: "Dark sky and coloured stars", change: { stretch: 0.35, colour: 0.75, stars: 0.6, sky: 0.7 } },
  { label: "By hand", help: "Starts dark, as recorded. You lift it with curve layers", change: { linear: true, layers: [layer({ kind: "curves", points: [arcsinh(300), ...straight().slice(1)] as Curves }, "Arcsinh curve", { blend: "light" })] } },
];
