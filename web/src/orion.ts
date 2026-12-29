// The drawn picture behind the start page: Orion with its real bright stars, and nebulae made of noise.
// The light is drawn once for each size of the window. Then one cheap pass shows it as any number of
// photos and any step of the edit would, and it runs only when something changes.
import { clamp } from "./dom";
import stars from "./orion.bin?url";

const HEAD = "precision highp float; varying vec2 p;";
const BOX = "attribute vec2 a; varying vec2 p; void main() { p = a * .5 + .5; gl_Position = vec4(a, 0., 1.); }";

/** Light of the nebulae around Orion. `o` is in degrees east and north of the Orion Nebula. */
const NEBULA = `${HEAD}
uniform vec2 size, at, turn; uniform float deg;
float h(vec2 q) { vec3 k = fract(vec3(q.xyx) * .1031); k += dot(k, k.yzx + 33.33); return fract((k.x + k.y) * k.z); }
float v(vec2 q) { vec2 i = floor(q), f = fract(q); f = f * f * f * (f * (f * 6. - 15.) + 10.);
  return mix(mix(h(i), h(i + vec2(1, 0)), f.x), mix(h(i + vec2(0, 1)), h(i + vec2(1, 1)), f.x), f.y); }
float fbm(vec2 q) { float s = 0., a = .5; for (int i = 0; i < 7; i++) { s += a * v(q); q = mat2(1.62, 1.18, -1.18, 1.62) * q + 7.3; a *= .5; } return s; }
float ridge(vec2 q) { float s = 0., a = .5; for (int i = 0; i < 6; i++) { float r = 1. - abs(2. * v(q) - 1.); s += a * r * r; q = mat2(1.62, 1.18, -1.18, 1.62) * q + 3.1; a *= .52; } return s; }
float spot(vec2 q, vec2 c, float r) { q -= c; return exp(-dot(q, q) / (r * r)); }
void main() {
  vec2 s = (p * size - at) / deg;
  float south = s.x * turn.x - s.y * turn.y, west = s.x * turn.y + s.y * turn.x;
  vec2 q = vec2(-west, -south) + 40.;
  vec2 warp = vec2(fbm(q * .7), fbm(q * .7 + 19.)) - .5;
  vec2 w = q + warp * 1.5, o = q - 40.;
  float big = fbm(w * .55 + 3.), fine = fbm(w * 1.9 + warp * 2.), thread = ridge(w * 1.25 + 5.);
  vec3 c = vec3(0.);
  /* thin dust and hydrogen between the stars */
  float veil = smoothstep(.36, .8, big) * (.35 + fine) * (exp(-dot(o - vec2(.8, 2.), o - vec2(.8, 2.)) / 42.) + .22);
  c += vec3(.034, .020, .015) * veil * (.6 + thread);
  /* the Orion Nebula */
  vec2 m = o + warp * .55; float r = length(m), way = dot(normalize(m + 1e-4), normalize(vec2(-.55, -.8)));
  float fan = .62 + .5 * way;
  float shell = ridge(m * 2.3 + warp * 3.);
  float wide = exp(-r / (1.05 * fan + .25)) * (.06 + 1.9 * shell * fine);
  float body = exp(-pow(r / (.62 * fan + .16), 1.35)) * (.10 + 1.5 * shell * shell + .3 * shell);
  float core = exp(-r * r / .055);
  float cold = smoothstep(.35, .75, fbm(m * 1.1 + 31.));
  c += mix(vec3(.30, .082, .088), vec3(.15, .105, .175), cold) * wide + mix(vec3(.74, .25, .30), vec3(.62, .36, .44), cold) * body + vec3(1.0, .86, .84) * core;
  c *= 1. - .82 * spot(o + warp * .3, vec2(.30, .27), .19) * smoothstep(.12, .30, length(o));
  c *= 1. - .55 * smoothstep(.50, .70, fbm(m * 3.1 + 11.)) * smoothstep(.1, .5, r) * exp(-r / 1.6);
  /* the Running Man */
  c += vec3(.10, .14, .23) * spot(o + warp * 2.2, vec2(.05, .72), .36) * thread * fine * 2.4;
  /* the Flame, and the bright curtain with the Horsehead */
  vec2 f = o - vec2(1.62, 3.55) + warp * .4;
  c += vec3(.25, .125, .07) * exp(-dot(f, f) / .12) * (.25 + 1.5 * thread) * (1. - .8 * exp(-f.x * f.x / .002));
  float edge = o.x - 1.48 - .16 * (fine - .5), tall = exp(-pow((o.y - 2.8) / .85, 2.));
  c += vec3(.15, .036, .045) * tall * (edge < 0. ? exp(edge / .5) : exp(-edge / .035)) * (.5 + fine);
  c += vec3(.05, .013, .017) * spot(o + warp, vec2(.7, 3.2), 1.6) * (.4 + 1.2 * thread);
  /* Barnard's Loop, and the ring around the head of Orion */
  vec2 l = o - vec2(-1.3, 2.9) + warp * .9; float d = length(l) - 7.15, side = dot(normalize(l), normalize(vec2(.75, -.66)));
  c += vec3(.046, .0125, .015) * exp(-d * d / (d < 0. ? 1.3 : .2)) * smoothstep(-.75, .45, side) * smoothstep(.30, .62, fbm(q * .42 + 9.)) * (.15 + 2.8 * thread * fine);
  vec2 a = o - vec2(0., 15.3) + warp; float g = length(a);
  c += vec3(.040, .009, .012) * smoothstep(4.6, 3., g) * (.3 + thread);
  /* the Witch Head by Rigel, and M78: starlight on dust is blue */
  vec2 b = o - vec2(-6.7, -1.6) + warp * .7;
  c += vec3(.028, .046, .085) * exp(-(b.x * b.x / .35 + b.y * b.y / 1.6)) * (.2 + 1.7 * thread);
  c += vec3(.035, .05, .09) * spot(o, vec2(-5.2, -2.8), 1.15) * (.5 + fine);
  c += vec3(.05, .07, .10) * spot(o + warp * 2.4, vec2(2.9, 5.45), .34) * thread * fine * 2.;
  gl_FragColor = vec4(pow(clamp(c, 0., 1.), vec3(.4)), 1.);
}`;

const STAR_PLACE = `attribute vec4 a; attribute vec3 c; varying vec3 k; varying float r; uniform vec2 size;
void main() { gl_Position = vec4(a.xy / size * 2. - 1., 0., 1.); gl_PointSize = a.z; r = a.z; k = c * a.w; }`;
const STAR_LIGHT = `precision highp float; varying vec3 k; varying float r; uniform float unit;
void main() { float d = length(gl_PointCoord - .5) * r / unit, b = max(k.r, max(k.g, k.b));
  float core = exp(-d * d / .62) * b, halo = b > 6. ? .055 * sqrt(b) * exp(-d / (.9 + .32 * sqrt(b))) : 0.;
  float edge = smoothstep(.5, .4, length(gl_PointCoord - .5));
  gl_FragColor = vec4((min(vec3(1.), k * exp(-d * d / .62)) + k / b * halo) * edge, 1.); }`;

/** Shows the light. x along the line: 0 is one photo, 0.5 all photos stacked, 1 the finished picture. */
const SHOW = `${HEAD}
uniform sampler2D nebula, stars, grain; uniform vec2 size, off; uniform float at, spread, reach, side, cell; uniform vec4 trail;
void main() {
  vec2 px = p * size;
  float x = clamp(at + (clamp((px.x - side) / (size.x - 2. * side), 0., 1.) - at) * spread, 0., 1.);
  x = min(x, reach);
  float n = exp2(7. * clamp(x * 2., 0., 1.)), e = clamp(x * 2. - 1., 0., 1.);
  float stretch = smoothstep(0., .4, e), colour = smoothstep(.22, .72, e), small = smoothstep(.62, 1., e);
  vec3 light = pow(texture2D(nebula, p).rgb, vec3(2.5));
  vec3 star = texture2D(stars, p).rgb;
  vec3 haze = vec3(.031, .027, .025) * (1. + .5 * (1. - p.y) - .25 * p.x);
  vec3 g = (texture2D(grain, (floor(px / cell) + off) / 256.).rgb - .5) * 7.;
  /* a satellite crossed one of the photos. The stack leaves it out. */
  vec2 t = trail.zw - trail.xy, u = px - trail.xy; float along = dot(u, t) / dot(t, t);
  float sat = exp(-pow(length(u - t * along) / (cell * .8), 2.)) * smoothstep(0., .02, along) * smoothstep(1., .98, along) * .22 * clamp(1.6 - n * .3, 0., 1.);
  vec3 c = light + haze * (1. - .93 * stretch) + sat + g * .034 * inversesqrt(n) * (1. - .55 * colour);
  float gain = exp(mix(log(5.), log(34.), stretch)), l = max(.0005, dot(c, vec3(.3, .5, .2)));
  float bright = log(gain * l + sqrt(gain * gain * l * l + 1.)) / log(gain + sqrt(gain * gain + 1.));
  vec3 shown = c / l * bright;
  float grey = dot(shown, vec3(.3, .5, .2));
  shown = max(vec3(0.), mix(vec3(grey), shown, mix(.75, 1.08, colour)));
  shown = shown / (1. + max(0., max(shown.r, max(shown.g, shown.b)) - .82) * .75);
  vec3 s = star * mix(.8, 1., stretch); s = mix(s, pow(s, vec3(1.7)), small);
  gl_FragColor = vec4(1. - (1. - clamp(shown, 0., 1.)) * (1. - clamp(s, 0., 1.)), 1.);
}`;

type Program = { program: WebGLProgram; at: Record<string, WebGLUniformLocation | null> };
/** East, north, magnitude, and a value by chance for the colour. */
type Star = [number, number, number, number];

/** Repeatable values from 0 to 1. */
function chance(seed: number) {
  let s = seed;
  return () => (s = (s * 16807) % 2147483647) / 2147483647;
}

let sky: Star[] | undefined;
async function catalogue(): Promise<Star[]> {
  if (sky) return sky;
  const next = chance(77), all: Star[] = [];
  const file = await fetch(stars).then((r) => (r.ok ? r.arrayBuffer() : undefined)).catch(() => undefined);
  if (file) {
    const v = new DataView(file);
    for (let i = 0; i + 5 <= file.byteLength; i += 5) all.push([v.getInt16(i, true) / 1000, v.getInt16(i + 2, true) / 1000, v.getUint8(i + 4) / 20 - 1.5, next()]);
  }
  // Fainter stars than the catalogue has, by chance.
  for (let i = 0; i < 9000; i++) all.push([0.5 + 30 * (next() - 0.5), 5 + 30 * (next() - 0.5), 9.6 + 2.6 * next() ** 0.6, next()]);
  if (file) sky = all;
  return all;
}

/** What the picture shows. */
export type View = {
  /** The place on the line. */
  at: number;
  /** 1 shows the whole line from left to right, 0 the place `at` everywhere. */
  spread: number;
  /** The picture ends here when the light travels along the line at the start. */
  reach: number;
};

/** The picture on one canvas. It holds memory of the graphics chip until `free`. */
export class Orion {
  private light: { nebula?: WebGLTexture; stars?: WebGLTexture } = {};
  private grain: WebGLTexture;
  private box: WebGLBuffer;
  private show: Program;
  private list: Star[] = [];
  private unit = 1;
  private side = 0;
  /** Row of pixels that the line measures. */
  private row = 0;

  private constructor(private canvas: HTMLCanvasElement, private gl: WebGLRenderingContext) {
    this.box = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, this.box);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    this.show = this.compile(BOX, SHOW);
    const next = chance(5), grain = new Uint8Array(256 * 256 * 4).map(() => (255 * (next() + next() + next() + next())) / 4);
    this.grain = this.texture(256, 256, grain, gl.NEAREST, gl.REPEAT);
  }

  /** Nothing when the browser has no WebGL. The page works without the picture. */
  static async on(canvas: HTMLCanvasElement): Promise<Orion | undefined> {
    const gl = canvas.getContext("webgl", { alpha: false, antialias: false, powerPreference: "low-power" });
    if (!gl) return;
    const list = await catalogue();
    try {
      const orion = new Orion(canvas, gl);
      orion.list = list;
      return orion;
    } catch (e) {
      console.warn("No picture on the start page.", e);
      return;
    }
  }

  free() {
    this.gl.getExtension("WEBGL_lose_context")?.loseContext();
  }

  private compile(vertex: string, fragment: string): Program {
    const { gl } = this, program = gl.createProgram();
    for (const [type, text] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]] as const) {
      const shader = gl.createShader(type);
      if (!shader) throw new Error("The graphics chip is not available.");
      gl.shaderSource(shader, text);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
      gl.deleteShader(shader);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program) ?? "The picture cannot be drawn.");
    const at: Program["at"] = {};
    for (let i = gl.getProgramParameter(program, gl.ACTIVE_UNIFORMS) as number; i--; ) {
      const { name } = gl.getActiveUniform(program, i)!;
      at[name] = gl.getUniformLocation(program, name);
    }
    return { program, at };
  }

  private texture(width: number, height: number, data: Uint8Array | null, filter: number, wrap: number): WebGLTexture {
    const { gl } = this, t = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, t);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, data);
    for (const key of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, key, filter);
    for (const key of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, key, wrap);
    return t;
  }

  private fill(program: WebGLProgram) {
    const { gl } = this, a = gl.getAttribLocation(program, "a");
    gl.bindBuffer(gl.ARRAY_BUFFER, this.box);
    gl.enableVertexAttribArray(a);
    gl.vertexAttribPointer(a, 2, gl.FLOAT, false, 0, 0);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }

  /** Draws into a new texture of the size of the canvas. */
  private expose(old: WebGLTexture | undefined, draw: () => void): WebGLTexture {
    const { gl, canvas } = this;
    if (old) gl.deleteTexture(old);
    const t = this.texture(canvas.width, canvas.height, null, gl.LINEAR, gl.CLAMP_TO_EDGE), frame = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, frame);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t, 0);
    gl.viewport(0, 0, canvas.width, canvas.height);
    draw();
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.deleteFramebuffer(frame);
    return t;
  }

  /** Draws the light for a window of this size. `side` is the margin left and right of the line. */
  size(width: number, height: number, side: number) {
    const { gl, canvas } = this;
    // At most 2.2 million pixels, for the graphics chip of a tablet.
    const unit = (this.unit = Math.min(devicePixelRatio || 1, 2, Math.sqrt(2.2e6 / (width * height))));
    this.side = side;
    [canvas.width, canvas.height] = [Math.round(width * unit), Math.round(height * unit)];
    const [w, h] = [canvas.width, canvas.height];
    // The camera turns with the shape of the window: place of the nebula, degrees over the width, and the turn.
    const shape = width / height;
    const [x, y, field, turn] = shape > 1.5 ? [0.765, 0.47, 20.5, 30] : shape > 1 ? [0.74, 0.44, 16, 36] : [0.72, 0.6, width < 640 ? 10.5 : 13, 50];
    const [px, py, deg, cos, sin] = [x * w, h - y * height * unit, w / field, Math.cos((turn * Math.PI) / 180), Math.sin((turn * Math.PI) / 180)];
    this.row = Math.round(py);

    gl.disable(gl.BLEND);
    this.light.nebula = this.expose(this.light.nebula, () => {
      const { program, at } = this.compile(BOX, NEBULA);
      gl.useProgram(program);
      gl.uniform2f(at.size!, w, h);
      gl.uniform2f(at.at!, px, py);
      gl.uniform2f(at.turn!, cos, sin);
      gl.uniform1f(at.deg!, deg);
      this.fill(program);
      gl.deleteProgram(program);
    });
    this.light.stars = this.expose(this.light.stars, () => {
      gl.clearColor(0, 0, 0, 1);
      gl.clear(gl.COLOR_BUFFER_BIT);
      const data: number[] = [];
      for (const [east, north, magnitude, luck] of this.list) {
        const x = px + (-north * cos - east * sin) * deg, y = py + (-east * cos + north * sin) * deg;
        if (x < -90 || y < -90 || x > w + 90 || y > h + 90) continue;
        const bright = 0.42 * 10 ** (-0.4 * (magnitude - 8.3) * 0.78);
        // Betelgeuse is red. The other bright stars of Orion are blue.
        const betelgeuse = magnitude < 1.5 && Math.hypot(east - 5, north - 12.8) < 0.4;
        const warm = betelgeuse ? 1 : magnitude < 5 ? -0.55 : (luck - 0.55) * 1.5;
        const colour = warm > 0 ? [1, 1 - 0.3 * warm, 1 - 0.62 * warm] : [1 + 0.34 * warm, 1 + 0.14 * warm, 1];
        data.push(x, y, Math.min(170, (bright > 6 ? 14 + 9 * bright ** 0.425 : 7) * unit), bright, ...colour);
      }
      const { program, at } = this.compile(STAR_PLACE, STAR_LIGHT), buffer = gl.createBuffer();
      gl.useProgram(program);
      gl.enable(gl.BLEND);
      gl.blendFunc(gl.ONE, gl.ONE);
      gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(data), gl.STATIC_DRAW);
      const [a, c] = [gl.getAttribLocation(program, "a"), gl.getAttribLocation(program, "c")];
      gl.enableVertexAttribArray(a);
      gl.vertexAttribPointer(a, 4, gl.FLOAT, false, 28, 0);
      gl.enableVertexAttribArray(c);
      gl.vertexAttribPointer(c, 3, gl.FLOAT, false, 28, 16);
      gl.uniform2f(at.size!, w, h);
      gl.uniform1f(at.unit!, unit);
      gl.drawArrays(gl.POINTS, 0, data.length / 7);
      gl.disableVertexAttribArray(a);
      gl.disableVertexAttribArray(c);
      gl.disable(gl.BLEND);
      gl.deleteBuffer(buffer);
      gl.deleteProgram(program);
    });
  }

  /** Shows the picture. Returns its brightness from 0 to 1 along one row, for each pixel of the page. */
  draw({ at, spread, reach }: View, width: number): Float32Array {
    const { gl, unit } = this, { program, at: u } = this.show, [w, h] = [this.canvas.width, this.canvas.height];
    const line = new Float32Array(Math.ceil(width));
    if (!this.light.nebula || !this.light.stars) return line;
    gl.useProgram(program);
    gl.viewport(0, 0, w, h);
    [this.light.nebula, this.light.stars, this.grain].forEach((t, i) => {
      gl.activeTexture(gl.TEXTURE0 + i);
      gl.bindTexture(gl.TEXTURE_2D, t);
    });
    gl.activeTexture(gl.TEXTURE0);
    gl.uniform1i(u.nebula!, 0);
    gl.uniform1i(u.stars!, 1);
    gl.uniform1i(u.grain!, 2);
    gl.uniform2f(u.size!, w, h);
    // Each number of photos has its own noise.
    const photos = Math.round(2 ** (14 * Math.min(at, 0.5)));
    gl.uniform2f(u.off!, (photos * 37) % 256, (photos * 91) % 256);
    gl.uniform1f(u.at!, at);
    gl.uniform1f(u.spread!, spread);
    gl.uniform1f(u.reach!, reach);
    gl.uniform1f(u.side!, this.side * unit);
    gl.uniform1f(u.cell!, Math.max(1, Math.round(unit)));
    gl.uniform4f(u.trail!, w * 0.015, h * 0.16, w * 0.245, h * 0.52);
    this.fill(program);
    // The line is measured on the pixels of the screen.
    const bytes = new Uint8Array(w * 4);
    gl.readPixels(0, this.row, w, 1, gl.RGBA, gl.UNSIGNED_BYTE, bytes);
    line.forEach((_, i) => {
      const j = clamp(Math.round(i * unit), 0, w - 1) * 4;
      line[i] = (0.3 * bytes[j]! + 0.5 * bytes[j + 1]! + 0.2 * bytes[j + 2]!) / 255;
    });
    return line;
  }
}
