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

/// Dark landscape that stays with the tripod and hides the sky behind it.
pub struct Ground {
    /// Height of the horizon as a share of the frame, at the left and the right side.
    pub height: [f64; 2],
    /// Size of hills and trees as a share of the frame height.
    pub rough: f64,
    /// Mean brightness per channel, in sensor units.
    pub level: [f32; 3],
    /// Point lights (windows, lamps) that look like stars.
    pub lamps: usize,
}

/// A straight line of light: satellite or aircraft.
#[derive(Debug, Clone, Copy)]
pub struct Trail {
    pub from: [f64; 2],
    pub to: [f64; 2],
    pub level: f64,
}

/// A comet. It moves on a great circle against the stars, with the same speed all the time.
pub struct Comet {
    /// Head and end of the tail at the start of the session.
    pub head: V3,
    pub tail: V3,
    /// Axis of the great circle, and the speed in radians per hour.
    pub axis: V3,
    pub speed: f64,
    /// Total light of the nucleus, which looks like a star.
    pub nucleus: [f32; 3],
    /// Peak brightness of the round cloud around it, and of the tail.
    pub coma: [f32; 3],
    pub ion: [f32; 3],
    /// Half of the width of the coma at half of its brightness, in pixels.
    pub radius: f64,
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
    /// Light of a town at the right edge, per channel. It stays with the camera.
    pub town: [f32; 3],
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
    pub comet: Option<Comet>,
    /// Brightness range of the trails, in sensor units.
    pub satellite_level: [f64; 2],
    pub ground: Option<Ground>,
    /// Strength of thin cloud that drifts through the frame. 0.5 takes up to half of the light.
    pub haze: f32,
    /// Change of the star width between frames, relative RMS.
    pub seeing: f64,
    /// Speed of the sky over the sensor. 1 is a tripod, 0 a perfect tracker.
    pub drift: f64,
    /// Exposure factors, repeated over the session. Empty means equal exposures.
    pub brackets: Vec<f32>,
    pub seed: u64,
}

/// Positions of a star during one exposure.
const STEPS: usize = 3;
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
            town: [0.0; 3],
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
            comet: None,
            satellite_level: [100.0, 300.0],
            ground: None,
            haze: 0.0,
            seeing: 0.0,
            drift: 1.0,
            brackets: Vec::new(),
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

    /// Adds a comet near the picture centre. `motion` is its way against the stars in pixels per hour, and
    /// `light` the peak of its coma in sensor units. The nucleus has the light of a middling star.
    pub fn with_comet(mut self, motion: [f64; 2], light: f32) -> Self {
        let at = |x: f64, y: f64| unit([x / self.focal, y / self.focal, 1.0]);
        // Never exactly on a pixel.
        let (x, y) = (-0.06 * self.width as f64 + 0.3, 0.04 * self.height as f64 - 0.2);
        let (head, next) = (at(x, y), at(x + motion[0], y + motion[1]));
        let cross = |a: V3, b: V3| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let turn = cross(head, next);
        let sine = (turn[0] * turn[0] + turn[1] * turn[1] + turn[2] * turn[2]).sqrt();
        let length = 0.22 * self.width as f64;
        self.comet = Some(Comet {
            head,
            tail: at(x + 0.8 * length, y - 0.6 * length),
            axis: if sine > 0.0 { unit(turn) } else { [0.0, 0.0, 1.0] },
            speed: sine.asin(),
            nucleus: [14.0 * light, 20.0 * light, 13.0 * light],
            coma: [0.5 * light, light, 0.7 * light],
            ion: [0.12 * light, 0.22 * light, 0.3 * light],
            radius: 0.008 * self.width as f64,
        });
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
        SIDEREAL * seconds * self.drift
    }

    /// Camera with a longer lens on a tracker: small field, dithering, changing seeing.
    pub fn tracked(width: usize, height: usize, stars: usize, seed: u64) -> Self {
        let mut s = Scene::phone(width, height, 1, seed);
        let mut rng = Rng::new(seed ^ 0x7AC);
        s.focal = 12.0 * width as f64;
        s.distortion = [0.0; 2];
        s.stars = (0..stars)
            .map(|_| {
                let at = |r: f64| 1.3 * (r - 0.5) / 12.0;
                let dir = unit([at(rng.uniform()), at(rng.uniform()) * height as f64 / width as f64, 1.0]);
                let total = 90.0 * rng.uniform().max(1e-3).powf(-1.0) as f32;
                let warm = rng.uniform() as f32;
                Star { dir, flux: [total * (0.35 + 0.4 * warm), total, total * (0.85 - 0.45 * warm)] }
            })
            .collect();
        (s.exposure_s, s.interval_s, s.drift) = (120.0, 125.0, 0.002);
        (s.ois, s.seeing, s.psf_sigma) = (4.0, 0.2, 1.3);
        s
    }

    pub fn with_ground(mut self) -> Self {
        self.ground = Some(Ground { height: [0.22, 0.34], rough: 0.05, level: [6.0, 9.0, 7.0], lamps: 12 });
        self
    }

    /// Row of the horizon in a column. Everything below is ground.
    pub fn horizon(&self, x: f64) -> f64 {
        let Some(g) = &self.ground else { return f64::INFINITY };
        let t = x / self.width as f64;
        let phase = (self.seed % 97) as f64;
        let hills = [(3.0, 0.5), (7.3, 0.25), (17.0, 0.12), (61.0, 0.08), (173.0, 0.05)];
        let rough: f64 = hills.iter().map(|&(f, a)| a * (f * std::f64::consts::TAU * t + phase * f).sin()).sum();
        self.height as f64 * (1.0 - g.height[0] - (g.height[1] - g.height[0]) * t - g.rough * rough)
    }

    /// Brightness of the ground without noise, at a fixed place of the landscape.
    /// `lamps` comes from [`Scene::lamps`].
    pub fn ground_at(&self, channel: usize, x: f64, y: f64, lamps: &[(f64, f64, f64)]) -> f32 {
        let Some(g) = &self.ground else { return 0.0 };
        let s = 1000.0 / self.width as f64;
        let (u, v) = (x * s, y * s);
        let texture = 0.3 * (u * 0.13 + (v * 0.05).sin() * 3.0).sin()
            + 0.25 * (v * 0.31 + (u * 0.021).cos() * 4.0).sin()
            + 0.2 * (u * 0.9).sin() * (v * 0.8).cos();
        let mut out = g.level[channel] * (1.0 + texture) as f32;
        for &(lx, ly, level) in lamps {
            let d2 = (x - lx).powi(2) + (y - ly).powi(2);
            if d2 < 40.0 {
                out +=
                    (level * (-d2 / (2.0 * self.psf_sigma * self.psf_sigma)).exp()) as f32 * [1.0, 0.8, 0.45][channel];
            }
        }
        out
    }

    /// Position and peak brightness of the point lights in the landscape.
    pub fn lamps(&self) -> Vec<(f64, f64, f64)> {
        let mut rng = Rng::new(self.seed ^ 0x1A3F);
        let count = self.ground.as_ref().map_or(0, |g| g.lamps);
        let mut lamp = || {
            let x = rng.uniform() * self.width as f64;
            let top = self.horizon(x);
            (x, top + (0.1 + 0.8 * rng.uniform()) * (self.height as f64 - top), 60.0 + 500.0 * rng.uniform())
        };
        (0..count).map(|_| lamp()).collect()
    }

    /// Share of star light that passes the cloud, at a place in a frame.
    pub fn clarity(&self, frame: usize, x: f64, y: f64) -> f32 {
        if self.haze == 0.0 {
            return 1.0;
        }
        let w = self.width as f64;
        let (u, v, t) = (x / w, y / w, frame as f64 * 0.11);
        let wave =
            (5.0 * u + 3.0 * v - 2.0 * t).sin() + (4.0 * v - 6.5 * u + t + 1.0).sin() + (9.0 * u + 1.3 * t).cos() * 0.6;
        1.0 - self.haze * (wave / 2.6).clamp(0.0, 1.0) as f32
    }

    pub fn bracket(&self, frame: usize) -> f32 {
        if self.brackets.is_empty() { 1.0 } else { self.brackets[frame % self.brackets.len()] }
    }

    /// Star width of one frame (one standard deviation) in pixels.
    pub fn sigma(&self, frame: usize) -> f64 {
        let mut rng = Rng::new(self.seed ^ 0x5EE1 ^ ((frame as u64) << 18));
        self.psf_sigma * (1.0 + self.seeing * rng.normal()).clamp(0.6, 2.5)
    }

    fn start(&self, frame: usize) -> Rng {
        Rng::new(self.seed.wrapping_mul(31).wrapping_add(frame as u64 + 1))
    }

    fn draw_trail(&self, rng: &mut Rng) -> Option<Trail> {
        let (w, h) = (self.width as f64, self.height as f64);
        (rng.uniform() < self.satellite_rate).then(|| Trail {
            from: [rng.uniform() * w, 0.0],
            to: [rng.uniform() * w, h],
            level: self.satellite_level[0] + (self.satellite_level[1] - self.satellite_level[0]) * rng.uniform(),
        })
    }

    /// The satellite in one frame, if there is one.
    pub fn trail(&self, frame: usize) -> Option<Trail> {
        self.draw_trail(&mut self.start(frame))
    }

    /// Stars, nebulae and comet of one channel at every pixel, as a perfect camera would see them with
    /// the geometry of `frame`: no noise, sky level, haze, shading or ground. In sensor units.
    pub fn truth(&self, frame: usize, channel: usize) -> Vec<f32> {
        let mut light = vec![0f32; self.width * self.height];
        self.sky_light(&mut light, frame, self.psf_sigma, |_, _| channel, |_, _| 1.0);
        light
    }

    /// Position of the head of the comet at mid-exposure.
    pub fn comet_at(&self, frame: usize) -> Option<[f64; 2]> {
        let t = self.mid(frame);
        self.project_at(self.comet_ends(t)?[0], t, self.shift(frame))
    }

    /// Head and end of the tail.
    fn comet_ends(&self, seconds: f64) -> Option<[V3; 2]> {
        let c = self.comet.as_ref()?;
        Some([c.head, c.tail].map(|v| rotate(v, c.axis, c.speed * seconds / 3600.0)))
    }

    /// Light of the comet alone, like [`Scene::truth`].
    pub fn comet_truth(&self, frame: usize, channel: usize) -> Vec<f32> {
        let mut light = vec![0f32; self.width * self.height];
        self.comet_light(&mut light, frame, self.psf_sigma, |_, _| channel, |_, _| 1.0);
        light
    }

    fn comet_light(
        &self,
        light: &mut [f32],
        frame: usize,
        sigma: f64,
        channel: impl Fn(usize, usize) -> usize,
        clear: impl Fn(usize, usize) -> f32,
    ) {
        let (w, shift, mid) = (self.width, self.shift(frame), self.mid(frame));
        let Some((c, [head, tail])) = self.comet.as_ref().zip(self.comet_ends(mid)) else { return };
        let (Some(a), Some(b)) = (self.project_at(head, mid, shift), self.project_at(tail, mid, shift)) else { return };
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let length = dx.hypot(dy);
        const REACH: f64 = 12.0;
        for (i, v) in light.iter_mut().enumerate() {
            let (x, y) = ((i % w) as f64 - a[0], (i / w) as f64 - a[1]);
            let r = x.hypot(y) / c.radius;
            let edge = 1.0 / (1.0 + REACH * REACH);
            let round = (1.0 / (1.0 + r * r) - edge).max(0.0) as f32;
            let along = (x * dx + y * dy) / (length * length);
            let width = c.radius * (0.6 + 2.5 * along.max(0.0));
            let across = (x * dy - y * dx) / length / width;
            // Rises inside of the coma, so the tail has no edge at the head.
            let ion = if (0.0..1.0).contains(&along) && across.abs() < 5.0 {
                ((1.0 - along) * (1.0 - (-20.0 * along).exp()) * (-0.5 * across * across).exp()) as f32
            } else {
                0.0
            };
            if round + ion > 0.0 {
                let c = (channel(i % w, i / w), c);
                *v += (round * c.1.coma[c.0] + ion * c.1.ion[c.0]) * clear(i % w, i / w);
            }
        }
        let norm = 1.0 / (std::f64::consts::TAU * sigma * sigma * STEPS as f64);
        for t in self.steps(frame) {
            let Some([px, py]) = self.comet_ends(t).and_then(|e| self.project_at(e[0], t, shift)) else { continue };
            self.spot(px, py, sigma, |x, y, g| {
                light[y * w + x] += c.nucleus[channel(x, y)] * clear(x, y) * (g * norm) as f32;
            });
        }
    }

    /// Moments of one exposure at which the stars are drawn.
    fn steps(&self, frame: usize) -> [f64; STEPS] {
        let start = frame as f64 * self.interval_s;
        std::array::from_fn(|k| start + self.exposure_s * (k as f64 + 0.5) / STEPS as f64)
    }

    /// Adds glows, stars and the comet.
    fn sky_light(
        &self,
        light: &mut [f32],
        frame: usize,
        sigma: f64,
        channel: impl Fn(usize, usize) -> usize,
        clear: impl Fn(usize, usize) -> f32,
    ) {
        let (w, h) = (self.width, self.height);
        let shift = self.shift(frame);
        for glow in &self.glows {
            let Some([px, py]) = self.project(glow.dir, frame) else { continue };
            let reach = 4.0 * glow.radius;
            let k = 0.5 / (glow.radius * glow.radius);
            for y in (py - reach).max(0.0) as usize..(py + reach).clamp(0.0, h as f64) as usize {
                for x in (px - reach).max(0.0) as usize..(px + reach).clamp(0.0, w as f64) as usize {
                    let d2 = (x as f64 - px).powi(2) + (y as f64 - py).powi(2);
                    light[y * w + x] += glow.level[channel(x, y)] * clear(x, y) * (-d2 * k).exp() as f32;
                }
            }
        }
        self.comet_light(light, frame, sigma, &channel, &clear);
        let steps = self.steps(frame);
        let norm = 1.0 / (std::f64::consts::TAU * sigma * sigma * STEPS as f64);
        for star in &self.stars {
            for t in steps {
                let Some([px, py]) = self.project_at(star.dir, t, shift) else { continue };
                self.spot(px, py, sigma, |x, y, g| {
                    light[y * w + x] += star.flux[channel(x, y)] * clear(x, y) * (g * norm) as f32;
                });
            }
        }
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
        let mut rng = self.start(frame);
        let trail = self.draw_trail(&mut rng);
        let shift = self.shift(frame);
        let sigma = self.sigma(frame);
        let cloudy = self.cloudy.contains(&frame);
        let (star_gain, sky_gain) = if cloudy { (0.25, 1.8) } else { (1.0, 1.0) };
        let channel = |x: usize, y: usize| pattern[(y & 1) * 2 + (x & 1)] as usize;
        let clear = |x: usize, y: usize| self.clarity(frame, x as f64, y as f64) * star_gain;

        let mut light = vec![0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let slope = 1.0 + self.gradient * (x as f32 / w as f32 - 0.5);
                // Cloud reflects the light of the ground.
                let glow = 1.0 + 0.8 * (1.0 - self.clarity(frame, x as f64, y as f64));
                let c = channel(x, y);
                let (dx, dy) = (1.0 - x as f32 / w as f32, y as f32 / h as f32 - 0.3);
                let town = self.town[c] * (-dx / 0.15 - (dy / 0.4).powi(2)).exp();
                light[y * w + x] = (self.sky[c] * slope + town) * sky_gain * glow;
            }
        }
        self.sky_light(&mut light, frame, sigma, channel, clear);

        if let Some(Trail { from: a, to: b, level }) = trail {
            let len = (b[0] - a[0]).hypot(b[1] - a[1]);
            for i in 0..(len * 2.0) as usize {
                let t = i as f64 / (len * 2.0);
                self.spot(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, sigma, |x, y, g| {
                    light[y * w + x] += (level * g * 0.25) as f32;
                });
            }
        }

        if self.ground.is_some() {
            let lamps = self.lamps();
            for x in 0..w {
                let gx = x as f64 - shift[0];
                let top = self.horizon(gx) + shift[1];
                for y in top.floor().max(0.0) as usize..h {
                    // The first pixel is partly sky.
                    let share = (y as f64 + 1.0 - top).clamp(0.0, 1.0) as f32;
                    let ground = self.ground_at(channel(x, y), gx, y as f64 - shift[1], &lamps);
                    light[y * w + x] = light[y * w + x] * (1.0 - share) + ground * share;
                }
            }
        }
        let bracket = self.bracket(frame);
        if bracket != 1.0 {
            light.iter_mut().for_each(|l| *l *= bracket);
        }

        if self.shading != [0.0; 3] {
            for (i, l) in light.iter_mut().enumerate() {
                let (x, y) = (i % w, i / w);
                *l *= self.transmission(channel(x, y), (x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64);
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
    fn spot(&self, px: f64, py: f64, sigma: f64, mut f: impl FnMut(usize, usize, f64)) {
        // Four pixels hold all light of the usual star width.
        let r = (4.0f64).max((4.0 * sigma).ceil()) as i64;
        let (cx, cy) = (px.round() as i64, py.round() as i64);
        if cx < -r || cy < -r || cx > self.width as i64 + r || cy > self.height as i64 + r {
            return;
        }
        let k = 0.5 / (sigma * sigma);
        for y in (cy - r).max(0)..=(cy + r).min(self.height as i64 - 1) {
            for x in (cx - r).max(0)..=(cx + r).min(self.width as i64 - 1) {
                let d2 = (x as f64 - px).powi(2) + (y as f64 - py).powi(2);
                f(x as usize, y as usize, (-d2 * k).exp());
            }
        }
    }
}
