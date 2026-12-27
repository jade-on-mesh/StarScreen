//! Asteroid belts you can't set a course to: where on a jump to drop out so that you're in one. The
//! Aaron Halo circles Stanton's star in ten bands; any jump that crosses it passes through them, and
//! the distance left to the destination says when. Worked out here from where you are and StarMap's
//! positions, for the densest band, longest crossing first (more time to press the key).
//!
//! The bands are from the community's survey of the Halo (Cornerstone, cstone.space).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value as J};

use crate::fields_gen::id;
use crate::navcore as nc;
use crate::snapshot::Snapshot;
use crate::wire::Value;

/// Inner and outer edge in metres from the star, and how far it reaches above and below.
const HALO: [(f64, f64, f64); 10] = [
    (19.673e9, 19.715e9, 6.1e5), (19.815e9, 19.914e9, 2.06e6), (19.914e9, 20.071e9, 4.03e6), (20.129e9, 20.230e9, 2.9e6), (20.230e9, 20.407e9, 4.99e6),
    (20.407e9, 20.540e9, 4.99e6), (20.540e9, 20.750e9, 4.99e6), (20.793e9, 20.968e9, 3.48e6), (21.046e9, 21.132e9, 2.39e6), (21.159e9, 21.299e9, 2.0e6),
];
/// The densest (counted from 0).
const BEST: usize = 4;

/// The others you can set a course to, or nearly: (name, system, how).
const OTHERS: [(&str, &str, &str); 4] = [
    ("Yela's ring", "Stanton", "Jump to Yela: you arrive near its inner edge. Fly away from Yela to the flat band of rocks, 482 to 782 km from its centre."),
    ("Glaciem Ring", "Nyx", "Jump to Delamar (Levski): it sits in the ring."),
    ("Keeger Belt", "Nyx", "Jump to any of the QV Breaker stations: they sit in the belt."),
    ("Akiro Cluster", "Pyro", "It's in the star map: set a course straight there."),
];

/// Where a straight jump passes a band: metres left at its first and last edge.
pub fn crossing(from: [f64; 3], to: [f64; 3], band: (f64, f64, f64)) -> Option<(f64, f64)> {
    let d = nc::sub(to, from);
    let len = nc::len(d);
    let (a, b, c) = (d[0] * d[0] + d[1] * d[1], 2.0 * (from[0] * d[0] + from[1] * d[1]), from[0] * from[0] + from[1] * from[1]);
    if a < 1.0 || len < 1e9 {
        return None;
    }
    let mut cuts = vec![0.0, 1.0];
    for r in [band.0, band.1] {
        let q = b * b - 4.0 * a * (c - r * r);
        if q >= 0.0 {
            cuts.extend([(-b - q.sqrt()) / (2.0 * a), (-b + q.sqrt()) / (2.0 * a)].into_iter().filter(|t| (0.0..=1.0).contains(t)));
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.windows(2).find_map(|w| {
        let t = (w[0] + w[1]) / 2.0;
        let r = (c + b * t + a * t * t).max(0.0).sqrt();
        let z = from[2] + d[2] * t;
        // Not from inside the band: then you're there already.
        (w[0] > 0.0 && w[1] < 1.0 && r > band.0 && r < band.1 && z.abs() < band.2).then(|| (len * (1.0 - w[0]), len * (1.0 - w[1])))
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    pub from: String,
    pub to: String,
    /// Metres left at the band's first edge, its middle and its last edge.
    pub enter: f64,
    pub mid: f64,
    pub leave: f64,
    /// Metres flown before it.
    pub flown: f64,
}

/// Jumps from a place into the densest band, the longest crossing first.
pub fn ways(from: &str, at: [f64; 3], points: &[(String, [f64; 3])]) -> Vec<Way> {
    let mut v: Vec<Way> = points
        .iter()
        .filter_map(|(n, p)| {
            let (enter, leave) = crossing(at, *p, HALO[BEST])?;
            let mid = (enter + leave) / 2.0;
            Some(Way { from: from.to_owned(), to: n.clone(), enter, mid, leave, flown: nc::dist(at, *p) - mid })
        })
        .collect();
    v.sort_by(|a, b| (b.enter - b.leave).total_cmp(&(a.enter - a.leave)));
    v
}

/// Stanton's quantum destinations in open space or with a marker of their own: planets, moons,
/// Lagrange points and jump points.
fn points() -> Vec<(String, [f64; 3])> {
    let d = crate::starmap::DATA.lock().expect("starmap");
    // A planet and its moons are the same way to go: the biggest stands for them.
    let mut v: Vec<&crate::starmap::Container> = d.containers.iter().collect();
    v.sort_by(|a, b| b.body.radius_m.total_cmp(&a.body.radius_m));
    let mut out: Vec<(String, [f64; 3])> = Vec::new();
    for c in v
        .into_iter()
        .filter(|c| c.body.system == "Stanton" && matches!(c.body.kind.to_lowercase().as_str(), "planet" | "moon" | "lagrange point" | "jumppoint" | "jump point"))
    {
        if !out.iter().any(|o| nc::dist(o.1, c.body.pos) < 3e8) {
            out.push((tidy(&c.body.name), c.body.pos));
        }
    }
    out
}

/// "CRU L4" -> "CRU-L4", as the game writes it.
fn tidy(n: &str) -> String {
    match n.split_once(" L") {
        Some((a, b)) if a.len() == 3 && b.len() == 1 => format!("{a}-L{b}"),
        _ => n.to_owned(),
    }
}

/// Which band a place is in, if any, counted from 1.
fn band_at(p: [f64; 3]) -> Option<usize> {
    let r = p[0].hypot(p[1]);
    HALO.iter().position(|b| r >= b.0 && r <= b.1 && p[2].abs() <= b.2).map(|i| i + 1)
}

/// For the app: the jumps from where you are (or, when that isn't known or none work, from
/// Stanton's planets), and the other belts.
pub fn report() -> J {
    let v = crate::navigator::VIEW.lock().expect("nav view").clone();
    let pts = points();
    let here = v.pos.filter(|_| v.system.eq_ignore_ascii_case("Stanton"));
    let mut w = here.map(|p| ways(&v.here, p, &pts)).unwrap_or_default();
    let mine = !w.is_empty();
    w.truncate(6);
    if w.is_empty() {
        for n in ["Hurston", "Crusader", "ArcCorp", "Microtech"] {
            if let Some((name, p)) = pts.iter().find(|(x, _)| x.eq_ignore_ascii_case(n)) {
                w.extend(ways(name, *p, &pts).into_iter().take(2));
            }
        }
    }
    let d = crate::plan::drive_for(&crate::paths::data_dir(), &crate::plan::last_ship());
    json!({
        "here": mine,
        "in_band": here.and_then(band_at),
        "best_band": BEST + 1,
        "ways": w.iter().map(|w| json!({"from": w.from, "to": w.to, "enter": w.enter, "mid": w.mid, "leave": w.leave, "flown": w.flown, "window_s": (w.enter - w.leave) / d.speed})).collect::<Vec<_>>(),
        "others": OTHERS.iter().map(|(n, s, h)| json!({"name": n, "system": s, "how": h})).collect::<Vec<_>>(),
        "calling": CALL.load(Ordering::Relaxed),
        "loaded": !pts.is_empty(),
    })
}

/// "How do I get to the Aaron Halo?"
pub fn spoken() -> String {
    let v = crate::navigator::VIEW.lock().expect("nav view").clone();
    if let Some((n, _, how)) = OTHERS.iter().find(|o| o.1.eq_ignore_ascii_case(&v.system) && o.1 != "Stanton") {
        return format!("{n}: {how}");
    }
    let Some(at) = v.pos.filter(|_| v.system.eq_ignore_ascii_case("Stanton")) else {
        return "I need to know where you are first. Press Locate on the Navigation page, then ask me again.".into();
    };
    if let Some(b) = band_at(at) {
        return format!("You're in it: the Aaron Halo, band {b}.");
    }
    match ways(&v.here, at, &points()).first() {
        Some(w) => {
            CALL.store(true, Ordering::Relaxed);
            format!("Set a course for {} and drop out with {:.2} million kilometers left. I'll call it.", w.to, w.mid / 1e9)
        }
        None => "No jump from here crosses the Aaron Halo. Go to Hurston, then jump towards ArcCorp.".into(),
    }
}

// ---- Calling it out ----

/// You've asked to be told when to drop out.
pub static CALL: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Jump {
    /// Metres left when to drop out, and the band's edges.
    at: Option<(f64, f64, f64)>,
    to: String,
    last: Option<(std::time::Instant, f64)>,
    speed: f64,
    warned: bool,
    told: bool,
}

static JUMP: Mutex<Option<Jump>> = Mutex::new(None);

/// Every tick: the line for Navigation while a jump you want called is under way, and what to say.
pub fn tick(live: &Snapshot, snap: &mut Snapshot, now: std::time::Instant) -> Option<String> {
    let going = matches!(live.get(id::QT_STATE), Value::U8(4));
    let left = match live.get(id::QT_REMAINING) {
        Value::F32(m) if m.is_finite() && *m > 0.0 => Some(f64::from(*m)),
        _ => None,
    };
    let mut j = JUMP.lock().expect("belt jump");
    if !CALL.load(Ordering::Relaxed) || !going {
        *j = None;
        return None;
    }
    let left = left?;
    let j = j.get_or_insert_with(|| {
        let to = match live.get(id::QT_DEST) {
            Value::Str(s) => s.clone(),
            _ => String::new(),
        };
        let v = crate::navigator::VIEW.lock().expect("nav view").clone();
        let p = crate::navigator::place_named("Stanton", &[&to], &[]).map(|p| p.1);
        let at = v.pos.zip(p).and_then(|(a, b)| cross_from(a, b, left));
        Jump { at, to, ..Default::default() }
    });
    j.step(left, now, snap)
}

/// The crossing on a jump with `left` metres to go: None when that doesn't agree with where
/// StarScreen thinks you started (better nothing than a wrong call).
fn cross_from(from: [f64; 3], to: [f64; 3], left: f64) -> Option<(f64, f64, f64)> {
    let whole = nc::dist(from, to);
    if (whole - left).abs() > whole * 0.02 {
        return None;
    }
    crossing(from, to, HALO[BEST]).map(|(a, b)| ((a + b) / 2.0, a, b))
}

impl Jump {
    fn step(&mut self, left: f64, now: std::time::Instant, snap: &mut Snapshot) -> Option<String> {
        if let Some((t, l)) = self.last {
            let dt = now.saturating_duration_since(t).as_secs_f64();
            if dt > 0.05 && l > left {
                let v = (l - left) / dt;
                self.speed = if self.speed > 0.0 { self.speed * 0.7 + v * 0.3 } else { v };
            }
            if dt > 0.05 {
                self.last = Some((now, left));
            }
        } else {
            self.last = Some((now, left));
        }
        let Some((mid, enter, leave)) = self.at else {
            snap.put(id::NAV_BELT, Value::Str("Aaron Halo|This jump doesn't cross it|0".into()));
            return if std::mem::replace(&mut self.told, true) { None } else { Some(format!("This jump to {} doesn't cross the Aaron Halo as far as I can tell.", if self.to.is_empty() { "there" } else { &self.to })) };
        };
        let secs = if self.speed > 1.0 { (left - mid) / self.speed } else { f64::MAX };
        let what = if left < leave { "Past it".to_owned() } else if left <= enter { "Drop out now".to_owned() } else { format!("Drop out at {:.2} Gm left", mid / 1e9) };
        snap.put(id::NAV_BELT, Value::Str(format!("Aaron Halo|{what}|{mid:.0}")));
        // Words take a moment, and so does a hand: half a second ahead.
        if !self.told && secs <= 0.6 {
            self.told = true;
            CALL.store(false, Ordering::Relaxed);
            return (left > leave).then(|| "Drop out now!".to_owned());
        }
        if !self.warned && secs < 12.0 {
            self.warned = true;
            return (secs > 5.0).then(|| "Aaron Halo in ten seconds. Get ready to drop out.".to_owned());
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // StarMap's positions, metres.
    const HURSTON: [f64; 3] = [12.850e9, 0.0, 0.0];
    const ARCCORP: [f64; 3] = [18.588e9, -22.152e9, 0.0];
    const CRUSADER: [f64; 3] = [-18.962e9, -2.665e9, 0.0];

    #[test]
    fn where_to_drop_out() {
        // Miners' own figures for the middle of the belt: about 9.5 Gm left to ArcCorp, 13.5 back.
        let all = (19.673e9, 21.299e9, 5e6);
        let mid = |a, b| crossing(a, b, all).map(|(x, y)| (x + y) / 2e9).unwrap();
        assert!((mid(HURSTON, ARCCORP) - 9.8).abs() < 0.3, "{}", mid(HURSTON, ARCCORP));
        assert!((mid(ARCCORP, HURSTON) - 13.1).abs() < 0.4, "{}", mid(ARCCORP, HURSTON));
        // The densest band is narrower and inside it.
        let (a, b) = crossing(HURSTON, ARCCORP, HALO[BEST]).unwrap();
        assert!(a > b && a / 1e9 < 10.3 && b / 1e9 > 9.7, "{a} {b}");
        // Hurston to a point near it never gets that far out.
        assert_eq!(crossing(HURSTON, [11.565e9, 0.0, 0.0], HALO[BEST]), None);
        let w = ways("Hurston", HURSTON, &[("ArcCorp".into(), ARCCORP), ("Crusader".into(), CRUSADER)]);
        assert_eq!(w.len(), 1, "Crusader is inside the belt: {w:?}");
        assert_eq!(band_at([20.3e9, 0.0, 0.0]), Some(5));
        assert_eq!(band_at([20.3e9, 0.0, 6e6]), None);
        assert_eq!(tidy("CRU L4"), "CRU-L4");
        assert_eq!(tidy("Lyria"), "Lyria");
    }

    #[test]
    fn calls_the_drop() {
        let whole = nc::dist(HURSTON, ARCCORP);
        assert!(cross_from(HURSTON, ARCCORP, whole * 0.8).is_none(), "not where it thinks you were");
        let at = cross_from(HURSTON, ARCCORP, whole * 0.995);
        let (mid, _, leave) = at.unwrap();
        let mut j = Jump { at, to: "ArcCorp".into(), ..Default::default() };
        let (t0, v) = (std::time::Instant::now(), 2e8);
        let mut said = Vec::new();
        let mut snap = Snapshot::empty();
        for k in 0..1200 {
            let s = f64::from(k) * 0.1;
            let left = whole - v * s;
            if left <= 0.0 {
                break;
            }
            if let Some(l) = j.step(left, t0 + std::time::Duration::from_secs_f64(s), &mut snap) {
                said.push((l, left));
            }
        }
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].0.contains("ten seconds"));
        assert!(said[1].0.contains("now") && said[1].1 > leave && (said[1].1 - mid).abs() < v, "{said:?}");
        assert!(matches!(snap.get(id::NAV_BELT), Value::Str(s) if s.contains("Past it")));
    }
}
