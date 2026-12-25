//! Star field seen by an untracked phone on a tripod.
//!
//! The camera model here is written independently of `astro-core`, so a shared mistake
//! cannot hide an alignment error.

use crate::rng::Rng;

pub type V3 = [f64; 3];

pub struct Star {
    pub dir: V3,
    /// Total signal per channel for one exposure, in sensor units.
    pub flux: [f32; 3],
}

/// Soft glow, for nebulae and star clouds.
pub struct Glow {
    pub dir: V3,
    /// Radius (one standard deviation) in pixels.
    pub radius: f64,
    pub level: [f32; 3],
}

pub struct Scene {
    pub width: usize,
    pub height: usize,
    /// Focal length in pixels.
    pub focal: f64,
    pub centre: [f64; 2],
    /// Lens distortion: `r_image = r (1 + a r^2 + b r^4)`.
    pub distortion: [f64; 2],
    pub axis: V3,
    /// Seconds from the start of one exposure to the start of the next.
    pub interval_s: f64,
    pub exposure_s: f64,
    pub psf_sigma: f64,
    pub sky: [f32; 3],
    /// Relative sky brightness change from left to right.
    pub gradient: f32,
    /// Loss of light towards the corners per channel: 0.6 leaves 40% there.
    pub shading: [f32; 3],
    /// Store the shading in the file, as most phones do.
    pub shading_map: bool,
    pub gain: f32,
    pub read_noise: f32,
    pub black: f32,
    pub white: f32,
    /// Image shift between frames from optical stabilisation, in pixels RMS.
    pub ois: f64,
    pub hot: Vec<(usize, f32)>,
    /// Constant per-pixel offset RMS.
    pub fixed_pattern: f32,
    pub satellite_rate: f64,
    pub cloudy: Vec<usize>,
    pub stars: Vec<Star>,
    pub glows: Vec<Glow>,
    pub seed: u64,
}

const SIDEREAL: f64 = 7.292_115e-5;

fn unit(v: V3) -> V3 {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / n)
}

/// Rotates `v` around the unit axis `k`.
fn rotate(v: V3, k: V3, angle: f64) -> V3 {
    let (s, c) = angle.sin_cos();
    let dot = (0..3).map(|i| k[i] * v[i]).sum::<f64>();
    let cross = [k[1] * v[2] - k[2] * v[1], k[2] * v[0] - k[0] * v[2], k[0] * v[1] - k[1] * v[0]];
    [0, 1, 2].map(|i| v[i] * c + cross[i] * s + k[i] * dot * (1.0 - c))
}

impl Scene {
    /// Phone main camera, scaled to the requested frame size.
    pub fn phone(width: usize, height: usize, stars: usize, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let focal = 0.72 * width as f64;
        let mut list = Vec::with_capacity(stars);
        while list.len() < stars {
            // Uniform on the sphere, limited to a cone wider than the field of view.
            let v = [rng.normal(), rng.normal(), rng.normal()];
            let dir = unit(v);
            if dir[2] < 0.6 {
                continue;
            }
            // Star counts grow by a factor of about 3 per magnitude.
            let total = 90.0 * rng.uniform().max(1e-3).powf(-1.0) as f32;
            let warm = rng.uniform() as f32;
            let flux = [total * (0.35 + 0.4 * warm), total, total * (0.85 - 0.45 * warm)];
            list.push(Star { dir, flux });
        }
        let pixels = width * height;
        let hot =
            (0..pixels / 5000).map(|_| (rng.below(pixels), 60.0 + 900.0 * rng.uniform().powi(3) as f32)).collect();
        Scene {
            width,
            height,
            focal,
            centre: [width as f64 / 2.0 - 0.5 + 6.0, height as f64 / 2.0 - 0.5 - 4.0],
            distortion: [0.04, -0.015],
            axis: unit([0.25, 0.75, 0.45]),
            interval_s: 10.0,
            exposure_s: 6.0,
            psf_sigma: 0.8,
            sky: [35.0, 60.0, 45.0],
            gradient: 0.4,
            shading: [0.0; 3],
            shading_map: false,
            gain: 2.0,
            read_noise: 4.0,
            black: 64.0,
            white: 1023.0,
            ois: 0.5,
            hot,
            fixed_pattern: 1.0,
            satellite_rate: 0.15,
            cloudy: Vec::new(),
            stars: list,
            glows: Vec::new(),
            seed,
        }
    }

    /// Adds a nebula with a bright core, a faint cloud, and a diagonal band of star clouds.
    pub fn with_glows(mut self) -> Self {
        let mut rng = Rng::new(self.seed ^ 0x6106);
        let s = self.width as f64 / 1000.0;
        let at = |x: f64, y: f64| unit([x, y, 1.0]);
        self.glows.push(Glow { dir: at(-0.2, 0.05), radius: 9.0 * s, level: [14.0, 9.0, 8.0] });
        self.glows.push(Glow { dir: at(-0.19, 0.06), radius: 28.0 * s, level: [5.0, 2.0, 2.0] });
        self.glows.push(Glow { dir: at(0.25, 0.2), radius: 35.0 * s, level: [1.5, 2.5, 3.0] });
        for i in 0..40 {
            let t = i as f64 / 39.0 * 1.6 - 0.8;
            let v = 0.6 + 0.8 * rng.uniform() as f32;
            self.glows.push(Glow {
                dir: at(t + 0.1 * rng.normal(), -0.35 * t - 0.12 + 0.03 * rng.normal()),
                radius: (25.0 + 45.0 * rng.uniform()) * s,
                level: [0.9 * v, 1.6 * v, 0.9 * v],
            });
        }
        self
    }

    /// A session as a phone records it: long exposures at low ISO, a weak signal of a few
    /// sensor steps, and strong lens shading that differs between the colours.
    pub fn real_phone(width: usize, height: usize, stars: usize, seed: u64) -> Self {
        let mut s = Scene::phone(width, height, stars, seed).with_glows();
        (s.exposure_s, s.interval_s) = (16.0, 17.0);
        s.sky = [9.0, 19.0, 12.0];
        s.shading = [0.72, 0.65, 0.6];
        // The phone smooths the RAW values before it rounds them, so little noise is left.
        (s.gain, s.read_noise, s.fixed_pattern) = (0.007, 0.12, 0.02);
        // The nebulae of the other scenes are far brighter than the real ones.
        s.glows.iter_mut().for_each(|g| g.level = g.level.map(|v| v * 0.15));
        s
    }

    pub fn shift(&self, frame: usize) -> [f64; 2] {
        let mut rng = Rng::new(self.seed ^ 0x5151 ^ ((frame as u64) << 20));
        [rng.normal() * self.ois, rng.normal() * self.ois]
    }

    /// Share of light that the lens passes at a position from 0 to 1 in x and y.
    pub fn transmission(&self, channel: usize, u: f64, v: f64) -> f32 {
        let (w, h) = (self.width as f64, self.height as f64);
        let r2 = (((u - 0.5) * w).powi(2) + ((v - 0.5) * h).powi(2)) / ((w * w + h * h) / 4.0);
        // Falls quickly around the centre and flattens in the corners, as in small phone lenses.
        let fall = 1.0 - (1.0 + r2 / 0.35).powi(-2);
        1.0 - self.shading[channel] * (fall / 0.9328) as f32
    }

    fn angle(&self, seconds: f64) -> f64 {
        SIDEREAL * seconds
    }

    fn project_at(&self, dir: V3, seconds: f64, shift: [f64; 2]) -> Option<[f64; 2]> {
        let v = rotate(dir, self.axis, self.angle(seconds));
        if v[2] < 0.2 {
            return None;
        }
        let (x, y) = (v[0] / v[2], v[1] / v[2]);
        let r2 = x * x + y * y;
        let d = 1.0 + self.distortion[0] * r2 + self.distortion[1] * r2 * r2;
        Some([self.focal * x * d + self.centre[0] + shift[0], self.focal * y * d + self.centre[1] + shift[1]])
    }

    fn mid(&self, frame: usize) -> f64 {
        frame as f64 * self.interval_s + self.exposure_s / 2.0
    }

    /// Position of a sky direction at mid-exposure.
    pub fn project(&self, dir: V3, frame: usize) -> Option<[f64; 2]> {
        self.project_at(dir, self.mid(frame), self.shift(frame))
    }

    /// Sky direction seen by a pixel at mid-exposure.
    pub fn unproject(&self, p: [f64; 2], frame: usize) -> V3 {
        let s = self.shift(frame);
        let x = (p[0] - s[0] - self.centre[0]) / self.focal;
        let y = (p[1] - s[1] - self.centre[1]) / self.focal;
        let rd = (x * x + y * y).sqrt();
        let mut r = rd;
        for _ in 0..20 {
            r = rd / (1.0 + self.distortion[0] * r * r + self.distortion[1] * r.powi(4));
        }
        let k = if rd > 0.0 { r / rd } else { 1.0 };
        rotate(unit([x * k, y * k, 1.0]), self.axis, -self.angle(self.mid(frame)))
    }

    /// Sensor values of one frame.
    pub fn render(&self, frame: usize, pattern: [u8; 4]) -> Vec<u16> {
        let (w, h) = (self.width, self.height);
        let mut rng = Rng::new(self.seed.wrapping_mul(31).wrapping_add(frame as u64 + 1));
        let shift = self.shift(frame);
        let cloudy = self.cloudy.contains(&frame);
        let (star_gain, sky_gain) = if cloudy { (0.25, 1.8) } else { (1.0, 1.0) };
        let channel = |x: usize, y: usize| pattern[(y & 1) * 2 + (x & 1)] as usize;

        let mut light = vec![0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let slope = 1.0 + self.gradient * (x as f32 / w as f32 - 0.5);
                light[y * w + x] = self.sky[channel(x, y)] * slope * sky_gain;
            }
        }

        for glow in &self.glows {
            let Some([px, py]) = self.project(glow.dir, frame) else { continue };
            let reach = 4.0 * glow.radius;
            let k = 0.5 / (glow.radius * glow.radius);
            for y in (py - reach).max(0.0) as usize..(py + reach).clamp(0.0, h as f64) as usize {
                for x in (px - reach).max(0.0) as usize..(px + reach).clamp(0.0, w as f64) as usize {
                    let d2 = (x as f64 - px).powi(2) + (y as f64 - py).powi(2);
                    light[y * w + x] += glow.level[channel(x, y)] * star_gain * (-d2 * k).exp() as f32;
                }
            }
        }

        const STEPS: usize = 3;
        let start = frame as f64 * self.interval_s;
        let norm = 1.0 / (std::f64::consts::TAU * self.psf_sigma * self.psf_sigma * STEPS as f64);
        for star in &self.stars {
            for step in 0..STEPS {
                let t = start + self.exposure_s * (step as f64 + 0.5) / STEPS as f64;
                let Some([px, py]) = self.project_at(star.dir, t, shift) else { continue };
                self.spot(px, py, |x, y, g| {
                    light[y * w + x] += star.flux[channel(x, y)] * star_gain * (g * norm) as f32;
                });
            }
        }

        if self.shading != [0.0; 3] {
            for (i, l) in light.iter_mut().enumerate() {
                let (x, y) = (i % w, i / w);
                *l *= self.transmission(channel(x, y), (x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64);
            }
        }

        if rng.uniform() < self.satellite_rate {
            let a = [rng.uniform() * w as f64, 0.0];
            let b = [rng.uniform() * w as f64, h as f64];
            let len = (b[0] - a[0]).hypot(b[1] - a[1]);
            let level = 100.0 + 200.0 * rng.uniform();
            for i in 0..(len * 2.0) as usize {
                let t = i as f64 / (len * 2.0);
                self.spot(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, |x, y, g| {
                    light[y * w + x] += (level * g * 0.25) as f32;
                });
            }
        }

        let mut fixed = Rng::new(self.seed ^ 0xF1F1);
        let mut out = vec![0f32; w * h];
        for (o, l) in out.iter_mut().zip(&light) {
            let noise = (l * self.gain + self.read_noise * self.read_noise).sqrt();
            *o = l + noise * rng.normal() as f32 + self.fixed_pattern * fixed.normal() as f32;
        }
        for &(i, v) in &self.hot {
            out[i] += v;
        }
        out.iter().map(|v| (v + self.black).round().clamp(0.0, self.white) as u16).collect()
    }

    /// Calls `f` with the unnormalised Gaussian weight of each pixel near a point.
    fn spot(&self, px: f64, py: f64, mut f: impl FnMut(usize, usize, f64)) {
        const R: i64 = 4;
        let (cx, cy) = (px.round() as i64, py.round() as i64);
        if cx < -R || cy < -R || cx > self.width as i64 + R || cy > self.height as i64 + R {
            return;
        }
        let k = 0.5 / (self.psf_sigma * self.psf_sigma);
        for y in (cy - R).max(0)..=(cy + R).min(self.height as i64 - 1) {
            for x in (cx - R).max(0)..=(cx + R).min(self.width as i64 - 1) {
                let d2 = (x as f64 - px).powi(2) + (y as f64 - py).powi(2);
                f(x as usize, y as usize, (-d2 * k).exp());
            }
        }
    }
}
