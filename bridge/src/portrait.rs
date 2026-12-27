//! Your character's portrait, for the on-foot page: head and shoulders as you're wearing them,
//! drawn here from the game's own models (the panels couldn't: hair alone is tens of thousands of
//! strands) as a row of pictures turning from one side to the other. The panels turn it by going
//! through them, in their own colours.
//!
//! Picture kind 16, words of: width, height, pictures, how far it turns either way (rad × 1000);
//! then, as bytes, each picture's rows: first pixel, how many, then that many of light (0 to 255).
//! In a picture more than 255 wide, the first pixel and how many are counted in twos.

use std::sync::Arc;

use crate::planet::PlanetTex;
use crate::scfiles::V3;

pub const W: usize = 144;
pub const H: usize = 200;
pub const FRAMES: usize = 21;
/// How far it turns either way.
pub const TURN: f32 = 0.55;
/// What the panels have room for, in words.
const MOST: usize = 240_000;
/// And a device drawing at twice the size, which gets it at twice the size.
const MOST_HD: usize = 950_000;
/// Drawn this much bigger, then averaged down: smooth edges, and strands that aren't dotted.
const FINE: usize = 4;

/// What a triangle is, for how it takes the light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Skin,
    /// The body under the clothes: skin, but what's worn over it wins.
    Under,
    Cloth,
    Hair,
    Brow,
    Eye,
    Glass,
}

pub struct Scene {
    /// z up, the face towards −y, metres.
    pub pos: Vec<V3>,
    pub tri: Vec<([u32; 3], Kind)>,
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: V3) -> V3 {
    let l = dot(a, a).sqrt().max(1e-12);
    a.map(|x| x / l)
}

/// Corners at the same place (split where the texture has a seam) share their facing.
fn facings(s: &Scene) -> Vec<V3> {
    let mut at = std::collections::HashMap::new();
    let same: Vec<usize> = s.pos.iter().map(|p| { let n = at.len(); *at.entry(p.map(|x| (x * 20000.0).round() as i32)).or_insert(n) }).collect();
    let mut sum = vec![[0.0f32; 3]; at.len()];
    for (t, _) in &s.tri {
        let [a, b, c] = t.map(|i| s.pos[i as usize]);
        let n = cross(sub(b, a), sub(c, a));
        for i in t {
            let o = &mut sum[same[*i as usize]];
            *o = [o[0] + n[0], o[1] + n[1], o[2] + n[2]];
        }
    }
    same.iter().map(|&i| unit(sum[i])).collect()
}

/// The two eyeballs: middle and radius.
fn eyes(s: &Scene) -> Vec<(V3, f32)> {
    let mut on: Vec<V3> = s.tri.iter().filter(|t| t.1 == Kind::Eye).flat_map(|t| t.0.map(|i| s.pos[i as usize])).collect();
    if on.is_empty() {
        return Vec::new();
    }
    on.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mid = (on[0][0] + on[on.len() - 1][0]) / 2.0;
    let cut = on.partition_point(|p| p[0] < mid);
    [&on[..cut], &on[cut..]]
        .iter()
        .filter(|e| !e.is_empty())
        .map(|e| {
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for p in e.iter() {
                lo = [0, 1, 2].map(|k| lo[k].min(p[k]));
                hi = [0, 1, 2].map(|k| hi[k].max(p[k]));
            }
            // Across and up it's whole; the back may be cut away, so the depth is from the front.
            let r = ((hi[0] - lo[0]) + (hi[2] - lo[2])) / 4.0;
            ([(lo[0] + hi[0]) / 2.0, lo[1] + r, (lo[2] + hi[2]) / 2.0], r)
        })
        .collect()
}

struct View<'a> {
    s: &'a Scene,
    n: &'a [V3],
    eyes: &'a [(V3, f32)],
    /// The head's middle, which it turns about, and the picture's top.
    mid: [f32; 2],
    top: f32,
    /// Picture (fine) pixels a metre.
    k: f32,
}

const FW: usize = W * FINE;
const FH: usize = H * FINE;

impl View<'_> {
    /// The picture, and the same at twice the size.
    fn draw(&self, yaw: f32) -> (Vec<u8>, Vec<u8>) {
        let (sy, cy) = yaw.sin_cos();
        // Turned about the head's middle: x to the right, y away from you.
        let turn = |p: V3| [p[0] * cy + p[1] * sy, -p[0] * sy + p[1] * cy, p[2]];
        let at: Vec<V3> = self.s.pos.iter().map(|p| turn([p[0] - self.mid[0], p[1] - self.mid[1], p[2]])).collect();
        let mut depth = vec![f32::MAX; FW * FH];
        let mut which = vec![(u32::MAX, 0f32, 0f32); FW * FH];
        for (ti, (t, kind)) in self.s.tri.iter().enumerate() {
            let p = t.map(|i| at[i as usize]);
            let sx = p.map(|v| FW as f32 / 2.0 + v[0] * self.k);
            let sz = p.map(|v| (self.top - v[2]) * self.k);
            let (x0, x1) = (sx.iter().copied().fold(f32::MAX, f32::min), sx.iter().copied().fold(f32::MIN, f32::max));
            let (y0, y1) = (sz.iter().copied().fold(f32::MAX, f32::min), sz.iter().copied().fold(f32::MIN, f32::max));
            if x1 < 0.0 || y1 < 0.0 || x0 >= FW as f32 || y0 >= FH as f32 {
                continue;
            }
            let d = (sz[1] - sz[2]) * (sx[0] - sx[2]) + (sx[2] - sx[1]) * (sz[0] - sz[2]);
            if d.abs() < 1e-9 {
                continue;
            }
            // Brows and strands lie on the skin: a hair's breadth nearer, so it doesn't show through.
            let near = match kind { Kind::Brow => 0.0025, Kind::Hair => 0.0005, Kind::Under => -0.006, _ => 0.0 };
            for y in y0.max(0.0) as usize..=(y1 as usize).min(FH - 1) {
                for x in x0.max(0.0) as usize..=(x1 as usize).min(FW - 1) {
                    let (gx, gy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let u = ((sz[1] - sz[2]) * (gx - sx[2]) + (sx[2] - sx[1]) * (gy - sz[2])) / d;
                    let v = ((sz[2] - sz[0]) * (gx - sx[2]) + (sx[0] - sx[2]) * (gy - sz[2])) / d;
                    let w = 1.0 - u - v;
                    if u < 0.0 || v < 0.0 || w < 0.0 {
                        continue;
                    }
                    let z = u * p[0][1] + v * p[1][1] + w * p[2][1] - near;
                    let i = y * FW + x;
                    if z < depth[i] {
                        depth[i] = z;
                        which[i] = (ti as u32, u, v);
                    }
                }
            }
        }
        // Light from the upper left in front, a little from the right, and a glow at the edges.
        let key = unit([-0.5, -0.65, 0.6]);
        let fill = unit([0.8, -0.5, 0.1]);
        let half = unit([key[0], key[1] - 1.0, key[2]]);
        let mut fine = vec![0f32; FW * FH];
        let reach = (0.012 * self.k) as i32;
        for y in 0..FH {
            for x in 0..FW {
                let i = y * FW + x;
                let (ti, u, v) = which[i];
                if ti == u32::MAX {
                    continue;
                }
                let (t, kind) = self.s.tri[ti as usize];
                let w = 1.0 - u - v;
                let mix = |f: &dyn Fn(usize) -> V3| -> V3 {
                    let (a, b, c) = (f(t[0] as usize), f(t[1] as usize), f(t[2] as usize));
                    [0, 1, 2].map(|k| a[k] * u + b[k] * v + c[k] * w)
                };
                let mut n = unit(turn(mix(&|c| self.n[c])));
                if n[1] > 0.0 {
                    n = n.map(|x| -x);   // a strand or a hem seen from behind
                }
                // How shut in it is: what around it is nearer to you (eye sockets, under the chin).
                let mut shut = 0.0;
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1), (1, -1), (-1, -1)] {
                    for r in [reach / 3, reach] {
                        let (qx, qy) = (x as i32 + dx * r, y as i32 + dy * r);
                        if qx >= 0 && qy >= 0 && (qx as usize) < FW && (qy as usize) < FH {
                            let up = depth[i] - depth[qy as usize * FW + qx as usize];
                            shut += (up / 0.012).clamp(0.0, 1.0) * if up > 0.08 { 0.3 } else { 1.0 };
                        }
                    }
                }
                let open = 1.0 - 0.75 * (shut / 16.0);
                let lit = 0.13 + 0.80 * dot(n, key).max(0.0) + 0.16 * dot(n, fill).max(0.0);
                let edge = (1.0 - (-n[1]).clamp(0.0, 1.0)).powi(3);
                let shine = dot(n, half).max(0.0);
                let mut l = match kind {
                    Kind::Skin | Kind::Under => lit * 0.80 + 0.10 * shine.powi(18) + 0.18 * edge,
                    Kind::Cloth => lit * 0.62 + 0.22 * shine.powi(30) + 0.22 * edge,
                    Kind::Hair => {
                        // Strand by strand: each its own shade, brightest where it turns to the light.
                        let own = (ti.wrapping_mul(2_654_435_761) >> 24) as f32 / 255.0;
                        (lit * 0.42 + 0.30 * shine.powi(6)) * (0.70 + 0.5 * own) + 0.10 * edge
                    }
                    Kind::Brow => 0.10 + 0.12 * lit,
                    Kind::Glass => 0.12 + 0.75 * shine.powi(24) + 0.35 * edge,
                    Kind::Eye => {
                        let p = mix(&|c| self.s.pos[c]);
                        match self.eyes.iter().min_by(|a, b| (a.0[0] - p[0]).abs().total_cmp(&(b.0[0] - p[0]).abs())) {
                            Some((c, r)) => {
                                // Straight ahead is −y. The iris is about half the eyeball across.
                                let d = sub(p, *c).map(|x| x / r);
                                let out = (d[0] * d[0] + d[2] * d[2]).sqrt();
                                let glint = (d[0] + 0.17).hypot(d[2] - 0.20);
                                if d[1] < 0.0 && glint < 0.085 {
                                    1.15
                                } else if d[1] < 0.0 && out < 0.20 {
                                    0.03
                                } else if d[1] < 0.0 && out < 0.50 {
                                    if out > 0.44 { 0.14 } else { 0.26 + 0.5 * (out - 0.2) - 0.25 * d[2] }
                                } else {
                                    0.30 + 0.50 * lit
                                }
                            }
                            None => lit * 0.7,
                        }
                    }
                };
                l *= if kind == Kind::Eye { 0.45 + 0.55 * open } else { open };
                fine[i] = l;
            }
        }
        let down = |by: usize| {
            let (w, h, big) = (FW / by, FH / by, FINE / by);
            let mut out = vec![0u8; w * h];
            for y in 0..h {
                for x in 0..w {
                    let mut s = 0.0;
                    for dy in 0..by {
                        for dx in 0..by {
                            s += fine[(y * by + dy) * FW + x * by + dx];
                        }
                    }
                    s /= (by * by) as f32;
                    // The shoulders fade away at the bottom and the sides instead of being cut off.
                    let side = (x.min(w - 1 - x) as f32 / (14 * big) as f32).min(1.0);
                    let foot = ((h - 1 - y) as f32 / (34 * big) as f32).min(1.0);
                    let v = s.max(0.0).powf(0.85) * side * foot * foot.sqrt();
                    out[y * w + x] = (v * 255.0).min(255.0) as u8;
                }
            }
            out
        };
        (down(FINE), down(FINE / 2))
    }
}

/// Every picture, `h` being the character's height.
pub fn frames(s: &Scene, h: f32) -> Option<(Vec<Vec<u8>>, Vec<Vec<u8>>)> {
    let n = facings(s);
    let eyes = eyes(s);
    // The head: what's in the top eighth, without the pack or long hair's ends.
    let top = s.tri.iter().flat_map(|t| t.0).map(|i| s.pos[i as usize][2]).fold(f32::MIN, f32::max);
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for (t, k) in &s.tri {
        for p in t.map(|i| s.pos[i as usize]) {
            if p[2] > top - 0.10 * h && *k != Kind::Glass {
                lo = [lo[0].min(p[0]), lo[1].min(p[1])];
                hi = [hi[0].max(p[0]), hi[1].max(p[1])];
            }
        }
    }
    if lo[0] > hi[0] || !(0.5..3.0).contains(&h) {
        return None;
    }
    let tall = 0.208 * h;
    let v = View { s, n: &n, eyes: &eyes, mid: [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0], top: top + 0.012 * h, k: FH as f32 / tall };
    let yaws: Vec<f32> = (0..FRAMES).map(|i| TURN * (2.0 * i as f32 / (FRAMES - 1) as f32 - 1.0)).collect();
    // A few at a time: this PC is running the game.
    let mut out = vec![(Vec::new(), Vec::new()); FRAMES];
    std::thread::scope(|sc| {
        for (yaws, out) in yaws.chunks(FRAMES.div_ceil(3)).zip(out.chunks_mut(FRAMES.div_ceil(3))) {
            let v = &v;
            sc.spawn(move || {
                for (y, o) in yaws.iter().zip(out) {
                    *o = v.draw(*y);
                }
            });
        }
    });
    Some(out.into_iter().unzip())
}

/// The pictures, `wide` across, packed for the panels.
pub fn pack(frames: &[Vec<u8>], wide: usize, rev: i32) -> Option<PlanetTex> {
    let mut b: Vec<u8> = Vec::new();
    let (high, unit) = (wide * H / W, if wide > 255 { 2 } else { 1 });
    for v in [wide as u16, high as u16, frames.len() as u16, (TURN * 1000.0) as u16] {
        b.extend(v.to_le_bytes());
    }
    for f in frames {
        for row in f.chunks(wide) {
            let a = row.iter().position(|v| *v > 3).unwrap_or(0) / unit * unit;
            let z = row.iter().rposition(|v| *v > 3).map_or(a, |z| (z + 1).next_multiple_of(unit));
            b.push((a / unit) as u8);
            b.push(((z - a) / unit) as u8);
            b.extend(&row[a..z]);
        }
    }
    const COLS: usize = 1024;
    b.resize(b.len().div_ceil(COLS * 2) * COLS * 2, 0);
    let px: Vec<u16> = b.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    if wide > W && px.len() > MOST_HD && frames.len() > FRAMES / 2 + 1 {
        // A lot of armour: every other picture then; the panel blends between them.
        return pack(&frames.iter().step_by(2).cloned().collect::<Vec<_>>(), wide, rev);
    }
    (px.len() <= if wide > W { MOST_HD } else { MOST }).then(|| PlanetTex { kind: 16, rev, w: COLS as u16, h: (px.len() / COLS) as u16, lat0: 0.0, lon0: 0.0, dlat: 0.0, dlon: 0.0, px: Arc::new(px), hd: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box of a head on a box of a body, a nose towards you.
    fn boxes() -> Scene {
        let mut s = Scene { pos: Vec::new(), tri: Vec::new() };
        for (c, r, k) in [([0.0, 0.0, 1.65], [0.08, 0.10, 0.12], Kind::Skin), ([0.0, -0.11, 1.64], [0.012, 0.02, 0.02], Kind::Skin), ([0.0, 0.0, 1.3], [0.2, 0.1, 0.22], Kind::Cloth)] {
            let b = s.pos.len() as u32;
            for i in 0..8 {
                s.pos.push([0, 1, 2].map(|k| c[k] + if i >> k & 1 == 1 { r[k] } else { -r[k] }));
            }
            for q in [[0, 1, 5, 4], [1, 3, 7, 5], [3, 2, 6, 7], [2, 0, 4, 6], [4, 5, 7, 6], [0, 2, 3, 1]] {
                s.tri.push(([b + q[0], b + q[1], b + q[2]], k));
                s.tri.push(([b + q[0], b + q[2], b + q[3]], k));
            }
        }
        s
    }

    #[test]
    fn it_turns_and_packs_and_unpacks() {
        let (f, fine) = frames(&boxes(), 1.77).unwrap();
        assert!(pack(&fine, 2 * W, 7).is_some_and(|t| (t.px[0] as usize, t.px[1] as usize) == (2 * W, 2 * H)));
        assert_eq!(f.len(), FRAMES);
        let lit = |p: &[u8]| p.iter().filter(|v| **v > 20).count();
        assert!(f.iter().all(|p| lit(p) > W * H / 8 && lit(p) < W * H * 9 / 10));
        assert_ne!(f[0], f[FRAMES - 1]);
        let t = pack(&f, W, 7).unwrap();
        assert_eq!((t.kind, t.px[0] as usize, t.px[1] as usize, t.px[2] as usize), (16, W, H, FRAMES));
        assert_eq!(t.w as usize * t.h as usize, t.px.len());
        let b: Vec<u8> = t.px.iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut at = 8;
        for p in &f {
            for row in p.chunks(W) {
                let (a, n) = (b[at] as usize, b[at + 1] as usize);
                assert!(row.iter().enumerate().all(|(x, v)| if (a..a + n).contains(&x) { *v == b[at + 2 + x - a] } else { *v <= 3 }));
                at += 2 + n;
            }
        }
    }
}
