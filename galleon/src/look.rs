//! Drawing for the deck: shapes, text and line icons onto a picture, and the picture as a JPEG.

use std::sync::LazyLock;

use ab_glyph::{Font, FontRef, ScaleFont};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::icons::Icon;

/// 0xRRGGBB.
pub type Rgb = u32;

static FONT: LazyLock<FontRef<'static>> = LazyLock::new(|| FontRef::try_from_slice(include_bytes!("../assets/fonts/exo2-500.ttf")).expect("font"));
static BOLD: LazyLock<FontRef<'static>> = LazyLock::new(|| FontRef::try_from_slice(include_bytes!("../assets/fonts/exo2-700.ttf")).expect("font"));

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum At {
    Left,
    Middle,
    Right,
}

pub struct Canvas {
    pm: Pixmap,
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let f = |s: u32| {
        let (x, y) = ((a >> s & 255) as f32, (b >> s & 255) as f32);
        ((x + (y - x) * t.clamp(0.0, 1.0)).round() as u32) << s
    };
    f(16) | f(8) | f(0)
}

pub fn bytes(c: Rgb) -> [u8; 3] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

/// How light a color is, 0 to 1, as the eye has it (WCAG).
pub fn lightness(c: Rgb) -> f32 {
    let f = |s: u32| {
        let v = (c >> s & 255) as f32 / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(16) + 0.7152 * f(8) + 0.0722 * f(0)
}

/// How well text of one color reads on another: 1 not at all, 4.5 well.
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (a, b) = (lightness(a), lightness(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn paint(c: Rgb, alpha: f32) -> Paint<'static> {
    let [r, g, b] = bytes(c);
    let mut p = Paint { anti_alias: true, ..Default::default() };
    p.set_color(Color::from_rgba8(r, g, b, (alpha.clamp(0.0, 1.0) * 255.0) as u8));
    p
}

impl Canvas {
    pub fn new(w: u32, h: u32, c: Rgb) -> Canvas {
        let mut pm = Pixmap::new(w, h).expect("size");
        let [r, g, b] = bytes(c);
        pm.fill(Color::from_rgba8(r, g, b, 255));
        Canvas { pm }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.pm.width(), self.pm.height())
    }

    fn shape(&mut self, path: Option<tiny_skia::Path>, fill: Option<(Rgb, f32)>, line: Option<(Rgb, f32)>) {
        let Some(path) = path else { return };
        if let Some((c, a)) = fill {
            self.pm.fill_path(&path, &paint(c, a), FillRule::Winding, Transform::identity(), None);
        }
        if let Some((c, w)) = line {
            let s = Stroke { width: w, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
            self.pm.stroke_path(&path, &paint(c, 1.0), &s, Transform::identity(), None);
        }
    }

    /// A box with round corners.
    #[allow(clippy::too_many_arguments)]
    pub fn boxed(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, fill: Option<Rgb>, line: Option<(Rgb, f32)>) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
        let k = r * 0.448; // (what's left of the radius for a circle's Bézier handles)
        let mut p = PathBuilder::new();
        p.move_to(x + r, y);
        p.line_to(x + w - r, y);
        p.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
        p.line_to(x + w, y + h - r);
        p.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
        p.line_to(x + r, y + h);
        p.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
        p.line_to(x, y + r);
        p.cubic_to(x, y + k, x + k, y, x + r, y);
        p.close();
        self.shape(p.finish(), fill.map(|c| (c, 1.0)), line);
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: Rgb) {
        self.boxed(x, y, w, h, 0.0, Some(c), None);
    }

    pub fn circle(&mut self, x: f32, y: f32, r: f32, fill: Option<Rgb>, line: Option<(Rgb, f32)>) {
        self.shape(PathBuilder::from_circle(x, y, r), fill.map(|c| (c, 1.0)), line);
    }

    pub fn poly(&mut self, pts: &[(f32, f32)], fill: Option<Rgb>, line: Option<(Rgb, f32)>) {
        let mut p = PathBuilder::new();
        for (i, (x, y)) in pts.iter().enumerate() {
            if i == 0 { p.move_to(*x, *y) } else { p.line_to(*x, *y) }
        }
        p.close();
        self.shape(p.finish(), fill.map(|c| (c, 1.0)), line);
    }

    /// Lines of one color and width in one go: (x1, y1, x2, y2) each.
    pub fn lines(&mut self, l: &[[f32; 4]], c: Rgb, alpha: f32, width: f32) {
        let mut p = PathBuilder::new();
        for [a, b, x, y] in l {
            p.move_to(*a, *b);
            p.line_to(*x, *y);
        }
        let Some(path) = p.finish() else { return };
        let s = Stroke { width, line_cap: LineCap::Round, ..Default::default() };
        self.pm.stroke_path(&path, &paint(c, alpha), &s, Transform::identity(), None);
    }

    /// A line icon, `size` across, its middle at (x, y).
    pub fn icon(&mut self, i: Icon, x: f32, y: f32, size: f32, c: Rgb) {
        let k = size / 48.0;
        let mut p = PathBuilder::new();
        for stroke in i {
            for (n, (a, b)) in stroke.iter().enumerate() {
                let (a, b) = (x + (a - 24.0) * k, y + (b - 24.0) * k);
                if n == 0 { p.move_to(a, b) } else { p.line_to(a, b) }
            }
        }
        self.shape(p.finish(), None, Some((c, 3.0 * k)));
    }

    /// One line of text with its baseline at `y`. Returns its width.
    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, s: &str, x: f32, y: f32, size: f32, bold: bool, c: Rgb, at: At) -> f32 {
        let w = width(s, size, bold);
        let x0 = match at {
            At::Left => x,
            At::Middle => x - w / 2.0,
            At::Right => x - w,
        };
        let f: &FontRef = if bold { &BOLD } else { &FONT };
        let sf = f.as_scaled(size);
        let (pw, ph) = (self.pm.width() as i32, self.pm.height() as i32);
        let rgb = bytes(c);
        let mut cx = x0;
        let mut last = None;
        let px = self.pm.data_mut();
        for ch in s.chars() {
            let g = sf.glyph_id(ch);
            if let Some(l) = last {
                cx += sf.kern(l, g);
            }
            last = Some(g);
            if let Some(o) = f.outline_glyph(g.with_scale_and_position(size, ab_glyph::point(cx, y))) {
                let b = o.px_bounds();
                o.draw(|gx, gy, cover| {
                    let (qx, qy) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                    if qx < 0 || qy < 0 || qx >= pw || qy >= ph {
                        return;
                    }
                    let i = ((qy * pw + qx) * 4) as usize;
                    let a = cover.clamp(0.0, 1.0);
                    for k in 0..3 {
                        px[i + k] = (f32::from(px[i + k]) * (1.0 - a) + f32::from(rgb[k]) * a).round() as u8;
                    }
                });
            }
            cx += sf.h_advance(g);
        }
        w
    }

    /// Text that has to fit `max`: a little smaller, down to `least`, and then cut short.
    #[allow(clippy::too_many_arguments)]
    pub fn text_in(&mut self, s: &str, x: f32, y: f32, max: f32, size: f32, least: f32, bold: bool, c: Rgb, at: At) -> f32 {
        let mut z = size;
        while z > least && width(s, z, bold) > max {
            z -= 1.0;
        }
        self.text(&fit(s, max, z, bold), x, y, z, bold, c, at)
    }

    /// A picture (RGB, `w` across), scaled to fill the box.
    #[allow(clippy::too_many_arguments)]
    pub fn picture(&mut self, rgb: &[u8], w: usize, h: usize, x: i32, y: i32, bw: i32, bh: i32) {
        if rgb.len() < w * h * 3 || w == 0 || h == 0 || bw <= 0 || bh <= 0 {
            return;
        }
        let (pw, ph) = (self.pm.width() as i32, self.pm.height() as i32);
        let px = self.pm.data_mut();
        for dy in 0..bh {
            for dx in 0..bw {
                let (tx, ty) = (x + dx, y + dy);
                if tx < 0 || ty < 0 || tx >= pw || ty >= ph {
                    continue;
                }
                // The mean of what this pixel covers (or the nearest, scaling up).
                let span = |d: i32, n: usize, b: i32| {
                    let a = d as usize * n / b as usize;
                    (a, ((d as usize + 1) * n / b as usize).max(a + 1).min(n))
                };
                let ((x0, x1), (y0, y1)) = (span(dx, w, bw), span(dy, h, bh));
                let mut sum = [0u32; 3];
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        for k in 0..3 {
                            sum[k] += u32::from(rgb[(sy * w + sx) * 3 + k]);
                        }
                    }
                }
                let n = ((x1 - x0) * (y1 - y0)) as u32;
                let i = ((ty * pw + tx) * 4) as usize;
                for k in 0..3 {
                    px[i + k] = (sum[k] / n) as u8;
                }
            }
        }
    }

    /// Part of another picture, copied as it is.
    pub fn cut(&self, x: u32, y: u32, w: u32, h: u32) -> Canvas {
        let mut out = Canvas::new(w, h, 0);
        for r in 0..h.min(self.pm.height().saturating_sub(y)) {
            let n = w.min(self.pm.width().saturating_sub(x)) as usize * 4;
            let (a, b) = (((y + r) * self.pm.width() + x) as usize * 4, (r * w) as usize * 4);
            out.pm.data_mut()[b..b + n].copy_from_slice(&self.pm.data()[a..a + n]);
        }
        out
    }

    /// RGBA, everything opaque.
    pub fn pixels(&self) -> &[u8] {
        self.pm.data()
    }

    /// As the deck takes it: baseline, no chroma cut (text stays crisp).
    pub fn jpeg(&self, quality: u8) -> Vec<u8> {
        let mut out = Vec::with_capacity(32 * 1024);
        let mut e = jpeg_encoder::Encoder::new(&mut out, quality);
        e.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_4_4);
        e.encode(self.pm.data(), self.pm.width() as u16, self.pm.height() as u16, jpeg_encoder::ColorType::Rgba).expect("jpeg");
        out
    }
}

pub fn width(s: &str, size: f32, bold: bool) -> f32 {
    let f: &FontRef = if bold { &BOLD } else { &FONT };
    let sf = f.as_scaled(size);
    let mut last = None;
    let mut w = 0.0;
    for ch in s.chars() {
        let g = sf.glyph_id(ch);
        if let Some(l) = last {
            w += sf.kern(l, g);
        }
        w += sf.h_advance(g);
        last = Some(g);
    }
    w
}

/// The text, cut with "..." when it's longer than `max`.
pub fn fit(s: &str, max: f32, size: f32, bold: bool) -> String {
    if width(s, size, bold) <= max {
        return s.to_owned();
    }
    let mut t: Vec<char> = s.chars().collect();
    while !t.is_empty() {
        t.pop();
        let c = format!("{}…", t.iter().collect::<String>().trim_end());
        if width(&c, size, bold) <= max {
            return c;
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_and_encodes() {
        let mut c = Canvas::new(160, 160, 0x101820);
        c.boxed(2.0, 2.0, 156.0, 156.0, 18.0, Some(0x203040), Some((0xffffff, 2.0)));
        c.icon(crate::icons::MIC, 80.0, 60.0, 74.0, 0x8fe3f2);
        assert!(c.text_in("A label far too long for a key", 80.0, 130.0, 140.0, 24.0, 18.0, true, 0xffffff, At::Middle) <= 140.0);
        let j = c.jpeg(90);
        let mut d = jpeg_decoder::Decoder::new(&j[..]);
        d.decode().unwrap();
        let i = d.info().unwrap();
        assert_eq!((i.width, i.height), (160, 160));
        // Baseline: the deck takes nothing else.
        assert!(j.windows(2).any(|w| w == [0xff, 0xc0]) && !j.windows(2).any(|w| w == [0xff, 0xc2]));
        assert_eq!(fit("Port Tressler", 500.0, 24.0, false), "Port Tressler");
        assert!(contrast(0xffffff, 0) > 20.0);
    }
}
