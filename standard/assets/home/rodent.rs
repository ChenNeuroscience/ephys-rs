//! Renders the Dark and Light themes' rodent (rodent.png), a mouse modelled as blended 3D shapes and lit, sitting up,
//! winking, a paw on its hip and the other held out at you. It's a program of its own: put it in a new Cargo project as
//! src/main.rs, with `image = { version = "0.25", default-features = false, features = ["png"] }`, and run
//! `cargo run --release -- rodent.png`.
//!
//! The picture's 600 units square (y down, z towards the viewer), drawn 640 pixels, with a transparent background,
//! faded towards the top left as the other themes' pictures are.
use std::f32::consts::PI;

#[derive(Clone, Copy)]
struct V(f32, f32, f32);
impl V {
    fn add(self, o: V) -> V { V(self.0 + o.0, self.1 + o.1, self.2 + o.2) }
    fn sub(self, o: V) -> V { V(self.0 - o.0, self.1 - o.1, self.2 - o.2) }
    fn mul(self, k: f32) -> V { V(self.0 * k, self.1 * k, self.2 * k) }
    fn dot(self, o: V) -> f32 { self.0 * o.0 + self.1 * o.1 + self.2 * o.2 }
    fn len(self) -> f32 { self.dot(self).sqrt() }
    fn norm(self) -> V { self.mul(1.0 / self.len()) }
    fn div(self, o: V) -> V { V(self.0 / o.0, self.1 / o.1, self.2 / o.2) }
}

#[derive(Clone, Copy, PartialEq)]
enum M { Fur, Inner, Light, Dark }

fn ellipsoid(p: V, c: V, r: V) -> f32 {
    let q = p.sub(c);
    let k0 = q.div(r).len();
    let k1 = q.div(V(r.0 * r.0, r.1 * r.1, r.2 * r.2)).len();
    if k1 == 0.0 { -r.0.min(r.1).min(r.2) } else { k0 * (k0 - 1.0) / k1 }
}
fn sphere(p: V, c: V, r: f32) -> f32 { p.sub(c).len() - r }
fn capsule(p: V, a: V, b: V, r: f32) -> f32 {
    let pa = p.sub(a);
    let ba = b.sub(a);
    let h = (pa.dot(ba) / ba.dot(ba)).clamp(0.0, 1.0);
    pa.sub(ba.mul(h)).len() - r
}
/// The head's tilted, about the neck, by this many degrees (clockwise on the picture).
const TILT: f32 = -9.0;
const NECK: V = V(420.0, 335.0, 0.0);

/// Where `p` is in the head's own, untilted, space.
fn head_space(p: V) -> V {
    let (s, c) = (-TILT.to_radians()).sin_cos();
    let (x, y) = (p.0 - NECK.0, p.1 - NECK.1);
    V(NECK.0 + c * x - s * y, NECK.1 + s * x + c * y, p.2)
}

/// Where a point of the head is on the picture, tilted.
fn tilted(x: f32, y: f32) -> (f32, f32) {
    let (s, c) = TILT.to_radians().sin_cos();
    let (dx, dy) = (x - NECK.0, y - NECK.1);
    (NECK.0 + c * dx - s * dy, NECK.1 + s * dx + c * dy)
}

fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b + (a - b) * h - k * h * (1.0 - h)
}

/// The front surface's depth at (x, y) of an ellipsoid, for laying marks (the wink, the smile) on it.
fn surface_z(x: f32, y: f32, c: V, r: V) -> f32 {
    let t = 1.0 - ((x - c.0) / r.0).powi(2) - ((y - c.1) / r.1).powi(2);
    if t <= 0.0 { f32::MIN } else { c.2 + r.2 * t.sqrt() }
}

const HEAD_C: V = V(420.0, 272.0, 15.0);
const HEAD_R: V = V(82.0, 68.0, 64.0);
const SNOUT_C: V = V(420.0, 306.0, 52.0);
const SNOUT_R: V = V(34.0, 26.0, 32.0);

struct Scene { marks: Vec<(V, V, f32)>, tail: Vec<(V, f32)> }

impl Scene {
    fn new() -> Self {
        let face_z = |x: f32, y: f32| surface_z(x, y, HEAD_C, HEAD_R).max(surface_z(x, y, SNOUT_C, SNOUT_R));
        let mut marks = Vec::new();
        // An arc of short capsules, laid on the face: (x from, x to, y, rise, thickness).
        let mut arc = |x0: f32, x1: f32, y: f32, rise: f32, r: f32| {
            let n = 10;
            let pt = |i: usize| {
                let t = i as f32 / n as f32;
                let x = x0 + (x1 - x0) * t;
                let y = y - rise * (PI * t).sin();
                V(x, y, face_z(x, y) - r * 0.4)
            };
            for i in 0..n { marks.push((pt(i), pt(i + 1), r)); }
        };
        // The winking eye (on the viewer's right): a closed, smiling crease.
        arc(436.0, 464.0, 262.0, 7.0, 2.6);
        // The smile, under the nose.
        arc(404.0, 436.0, 324.0, -6.0, 2.2);
        // The tail, from behind the body, curling up to the right, tapering.
        let mut tail = Vec::new();
        for i in 0..=40 {
            let t = i as f32 / 40.0;
            let x = 480.0 + 110.0 * t;
            let y = 548.0 - 30.0 * t - 110.0 * t * t * t;
            let z = -10.0 + 20.0 * t;
            tail.push((V(x, y, z), 8.0 - 5.0 * t));
        }
        Scene { marks, tail }
    }

    /// The distance to the mouse, and what it's made of there.
    fn map(&self, p: V) -> (f32, M) {
        let body = ellipsoid(p, V(420.0, 455.0, 0.0), V(90.0, 112.0, 76.0));
        let h = head_space(p);
        let head = ellipsoid(h, HEAD_C, HEAD_R);
        let snout = ellipsoid(h, SNOUT_C, SNOUT_R);
        let mut d = smin(body, head, 22.0);
        d = smin(d, snout, 18.0);
        let mut m = M::Fur;
        let mut best = d;
        let mut take = |dd: f32, mm: M, d: &mut f32, k: f32| {
            *d = if k > 0.0 { smin(*d, dd, k) } else { d.min(dd) };
            if dd < best { best = dd; m = mm; }
        };
        // Ears, each a dish: an ellipsoid with a shallower one taken out of its front.
        for (x, z) in [(352.0, -4.0), (488.0, -4.0)] {
            let outer = ellipsoid(h, V(x, 200.0, z), V(46.0, 50.0, 14.0));
            let dish = ellipsoid(h, V(x, 206.0, z + 17.0), V(32.0, 36.0, 10.0));
            let ear = outer.max(-dish);
            let inner = -dish >= outer;
            take(ear, if inner { M::Inner } else { M::Fur }, &mut d, 6.0);
        }
        // Arms: one waving (on the winking side), the other with its paw on its hip.
        // The arm on the winking side, reaching forward, its paw out at you (at the camera).
        let elbow = V(530.0, 372.0, 60.0);
        let hand = V(506.0, 336.0, 150.0);
        let arm = capsule(p, V(486.0, 384.0, 30.0), elbow, 14.0).min(capsule(p, elbow, hand, 12.5));
        take(arm, M::Fur, &mut d, 10.0);
        take(ellipsoid(p, hand.add(V(0.0, 0.0, 8.0)), V(17.0, 16.0, 15.0)), M::Light, &mut d, 6.0);
        let hip = capsule(p, V(360.0, 384.0, 30.0), V(320.0, 420.0, 28.0), 14.0)
            .min(capsule(p, V(320.0, 420.0, 28.0), V(346.0, 456.0, 50.0), 12.5));
        take(hip, M::Fur, &mut d, 10.0);
        take(ellipsoid(p, V(352.0, 460.0, 56.0), V(16.0, 14.0, 12.0)), M::Light, &mut d, 6.0);
        // Feet, and the tail.
        for x in [384.0, 456.0] { take(ellipsoid(p, V(x, 560.0, 36.0), V(30.0, 10.0, 24.0)), M::Light, &mut d, 6.0); }
        let mut tail = f32::MAX;
        for w in self.tail.windows(2) { tail = tail.min(capsule(p, w[0].0, w[1].0, w[0].1)); }
        take(tail, M::Light, &mut d, 6.0);
        // The open eye (on the viewer's left), and the nose.
        let eye_z = surface_z(392.0, 260.0, HEAD_C, HEAD_R) - 6.0;
        take(sphere(h, V(392.0, 260.0, eye_z), 10.5), M::Dark, &mut d, 0.0);
        take(sphere(h, V(420.0, 300.0, 80.0), 9.5), M::Dark, &mut d, 0.0);
        for &(a, b, r) in &self.marks { take(capsule(h, a, b, r), M::Dark, &mut d, 0.0); }
        (d, m)
    }

    fn normal(&self, p: V) -> V {
        let e = 0.25;
        V(
            self.map(V(p.0 + e, p.1, p.2)).0 - self.map(V(p.0 - e, p.1, p.2)).0,
            self.map(V(p.0, p.1 + e, p.2)).0 - self.map(V(p.0, p.1 - e, p.2)).0,
            self.map(V(p.0, p.1, p.2 + e)).0 - self.map(V(p.0, p.1, p.2 - e)).0,
        )
        .norm()
    }

    fn shadow(&self, p: V, l: V) -> f32 {
        let mut s: f32 = 1.0;
        let mut t = 2.0;
        for _ in 0..64 {
            let h = self.map(p.add(l.mul(t))).0;
            if h < 0.05 { return 0.0; }
            s = s.min(10.0 * h / t);
            t += h.clamp(0.5, 20.0);
            if t > 300.0 { break; }
        }
        s.clamp(0.0, 1.0)
    }

    fn occlusion(&self, p: V, n: V) -> f32 {
        let mut o = 0.0;
        for i in 1..=5 {
            let h = 4.0 * i as f32;
            o += (h - self.map(p.add(n.mul(h))).0) / (2.0f32.powi(i));
        }
        (1.0 - o * 0.03).clamp(0.0, 1.0)
    }
}

fn hash(x: f32, y: f32) -> f32 {
    let h = (x * 127.1 + y * 311.7).sin() * 43758.547;
    h - h.floor()
}

/// The camera's here, looking at the picture (at z = 0), so what's nearer looks bigger.
const EYE: V = V(450.0, 330.0, 620.0);

/// Where a point is on the picture, seen from the camera.
fn project(p: V) -> (f32, f32) {
    let k = EYE.2 / (EYE.2 - p.2);
    (EYE.0 + (p.0 - EYE.0) * k, EYE.1 + (p.1 - EYE.1) * k)
}

fn shade(scene: &Scene, x: f32, y: f32) -> Option<[f32; 3]> {
    let dir = V(x, y, 0.0).sub(EYE).norm();
    let mut p = EYE.add(dir.mul(EYE.2 - 260.0));
    let mut hit = None;
    for _ in 0..1200 {
        let (d, m) = scene.map(p);
        if d < 0.01 { hit = Some(m); break; }
        p = p.add(dir.mul((d * 0.45).max(0.01)));
        if p.2 < -200.0 { break; }
    }
    let m = hit?;
    let n = scene.normal(p);
    let l = V(-0.5, -0.65, 0.58).norm();
    let v = EYE.sub(p).norm();
    let mut albedo = match m {
        M::Fur => [0.36, 0.32, 0.29],
        M::Inner => [0.30, 0.25, 0.23],
        M::Light => [0.55, 0.51, 0.47],
        M::Dark => [0.02, 0.018, 0.016],
    };
    // The belly's paler, fading out at its edges.
    if m == M::Fur && p.1 > 345.0 {
        let e = ((p.0 - 420.0) / 62.0).powi(2) + ((p.1 - 468.0) / 86.0).powi(2);
        let w = (1.0 - e).clamp(0.0, 1.0).powf(0.6) * ((p.2 - 20.0) / 30.0).clamp(0.0, 1.0);
        let belly = [0.62, 0.58, 0.53];
        for k in 0..3 { albedo[k] += (belly[k] - albedo[k]) * w; }
    }
    // A little fur.
    let grain = if m == M::Dark { 1.0 } else { 0.94 + 0.12 * hash((x * 1.7).floor(), (y * 0.6).floor()) };
    let diffuse = n.dot(l).max(0.0) * scene.shadow(p.add(n.mul(0.5)), l);
    let ao = scene.occlusion(p, n);
    let ambient = 0.28 * ao * (0.6 + 0.4 * (-n.1 * 0.5 + 0.5));
    let rim = (1.0 - n.dot(v).max(0.0)).powi(3) * 0.25 * ao;
    let h = l.add(v).norm();
    let (ks, shine) = if m == M::Dark { (0.9, 80.0) } else { (0.06, 10.0) };
    let spec = ks * n.dot(h).max(0.0).powf(shine) * diffuse.max(0.3);
    let c: Vec<f32> = albedo.iter().map(|a| a * grain * (1.15 * diffuse + ambient) + rim * 0.35 + spec).collect();
    Some([c[0], c[1], c[2]])
}

fn srgb(c: f32) -> f32 { if c <= 0.0031308 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 } }

fn main() {
    let out = std::env::args().nth(1).expect("the PNG to write");
    let scene = Scene::new();
    let px = 640u32;
    let scale = 600.0 / px as f32;
    let ss = 3;
    let mut img = image::RgbaImage::new(px, px);
    // Whiskers: (from, to), drawn over the picture.
    let mut whiskers = Vec::new();
    for side in [-1.0f32, 1.0] {
        for (dy, tilt) in [(-6.0, -14.0), (3.0, 0.0), (12.0, 14.0)] {
            let a = (420.0 + side * 22.0, 306.0 + dy);
            let b = (a.0 + side * 78.0, a.1 + tilt);
            let (a, b) = (tilted(a.0, a.1), tilted(b.0, b.1));
            whiskers.push((project(V(a.0, a.1, 80.0)), project(V(b.0, b.1, 64.0))));
        }
    }
    for j in 0..px {
        for i in 0..px {
            let (mut r, mut g, mut b, mut a) = (0.0, 0.0, 0.0, 0.0);
            for sy in 0..ss {
                for sx in 0..ss {
                    let x = (i as f32 + (sx as f32 + 0.5) / ss as f32) * scale;
                    let y = (j as f32 + (sy as f32 + 0.5) / ss as f32) * scale;
                    let mut sample = match shade(&scene, x, y) {
                        Some(c) => [c[0], c[1], c[2], 1.0],
                        None => {
                            // The shadow on the ground.
                            let e = ((x - 420.0) / 150.0).powi(2) + ((y - 566.0) / 20.0).powi(2);
                            [0.0, 0.0, 0.0, 0.45 * (-e * 2.5).exp() * if e < 1.6 { 1.0 } else { 0.0 }]
                        }
                    };
                    for &((x0, y0), (x1, y1)) in &whiskers {
                        let (dx, dy) = (x1 - x0, y1 - y0);
                        let t = (((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                        let d = ((x - x0 - t * dx).powi(2) + (y - y0 - t * dy).powi(2)).sqrt();
                        if d < 0.7 {
                            let w = 0.6 * (1.0 - t * 0.6);
                            let wc = 0.55;
                            for k in 0..3 { sample[k] = sample[k] * (1.0 - w) + wc * w; }
                            sample[3] = sample[3].max(w);
                        }
                    }
                    r += sample[0] * sample[3];
                    g += sample[1] * sample[3];
                    b += sample[2] * sample[3];
                    a += sample[3];
                }
            }
            let n = (ss * ss) as f32;
            let alpha = a / n;
            // Faded towards the top left, as the other pictures are.
            let (cx, cy) = ((i as f32 + 0.5) * scale, (j as f32 + 0.5) * scale);
            let dist = ((600.0 - cx).powi(2) + (600.0 - cy).powi(2)).sqrt() / (600.0 * 1.05);
            let fade = ((1.0 - dist) / (1.0 - 0.5)).clamp(0.0, 1.0);
            let (r, g, b) = if a > 0.0 { (r / a, g / a, b / a) } else { (0.0, 0.0, 0.0) };
            let q = |c: f32| (srgb(c.clamp(0.0, 1.0)) * 255.0).round() as u8;
            img.put_pixel(i, j, image::Rgba([q(r), q(g), q(b), (alpha * fade * 255.0).round() as u8]));
        }
    }
    img.save(out).unwrap();
}
