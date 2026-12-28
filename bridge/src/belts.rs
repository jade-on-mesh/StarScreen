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
        "every": kept().every,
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
            format!("Set a course for {}. The belt is at {:.2} million kilometers left. Once we're on our way I'll ask if you want me to drop us out.", w.to, w.mid / 1e9)
        }
        None => "No jump from here crosses the Aaron Halo. Go to Hurston, then jump towards ArcCorp.".into(),
    }
}

// ---- Calling it out ----

/// You've asked to be told when to drop out, on the next jump that crosses the belt.
pub static CALL: AtomicBool = AtomicBool::new(false);
/// You said yes: StarScreen drops out itself.
pub static DROP: AtomicBool = AtomicBool::new(false);

/// What there is to do or say. Words here are few and always the same: their sound is made ahead,
/// so that they come at once.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Ask whether StarScreen should drop out.
    Ask,
    /// Said at once, over anything else.
    Shout(&'static str),
    /// Said when there's a moment.
    Say(String),
    /// Leave quantum: the drive's own toggle.
    Toggle,
    /// It's still going: engines and ship off, then flight ready.
    Cut,
}

pub const NOW: &str = "Drop out now!";
pub const SOON: &str = "Aaron Halo in ten seconds. Get ready to drop out.";
pub const SOON_ME: &str = "Aaron Halo in ten seconds. I'll drop us out.";
pub const STUCK: &str = "The drive won't let go! Drop out now!";
/// Lines whose sound has to be there before it's needed.
pub const LINES: [&str; 4] = [NOW, SOON, SOON_ME, STUCK];

/// Kept between runs (belts.json): whether to ask on every jump that crosses the belt, and how long
/// before the mark the drive has to be told, in seconds, learned from where the drops ended.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Kept {
    every: bool,
    lead: f64,
}
impl Default for Kept {
    fn default() -> Self {
        Kept { every: false, lead: 0.3 }
    }
}
static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

fn kept() -> Kept {
    *KEPT.lock().expect("belts").get_or_insert_with(|| if cfg!(test) { Kept::default() } else { std::fs::read(crate::paths::data_dir().join("belts.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() })
}
fn keep(k: Kept) {
    *KEPT.lock().expect("belts") = Some(k);
    if !cfg!(test) {
        let _ = std::fs::write(crate::paths::data_dir().join("belts.json"), serde_json::to_vec(&k).unwrap_or_default());
    }
}
pub fn set_every(on: bool) {
    keep(Kept { every: on, ..kept() });
}

#[derive(Default)]
struct Jump {
    /// Metres left when to drop out, and the band's edges.
    at: Option<(f64, f64, f64)>,
    /// Where it started and where it's going.
    line: Option<([f64; 3], [f64; 3])>,
    to: String,
    since: Option<std::time::Instant>,
    /// When the distance last changed, and what it was.
    last: Option<(std::time::Instant, f64)>,
    speed: f64,
    asked: bool,
    warned: bool,
    told: bool,
    /// The drive was told to stop: when, with how much left; whether the power was cut too.
    dropping: Option<(std::time::Instant, f64)>,
    cut: bool,
    gave_up: bool,
}

static JUMP: Mutex<Option<Jump>> = Mutex::new(None);

/// Every tick: the line for Navigation while a jump you want called is under way, and what to do.
pub fn tick(live: &Snapshot, snap: &mut Snapshot, now: std::time::Instant) -> Vec<Act> {
    let going = matches!(live.get(id::QT_STATE), Value::U8(4));
    let left = match live.get(id::QT_REMAINING) {
        Value::F32(m) if m.is_finite() && *m > 0.0 => Some(f64::from(*m)),
        _ => None,
    };
    let mut j = JUMP.lock().expect("belt jump");
    if !going {
        // Out: by our hand, by yours, or there.
        return match j.take() {
            Some(x) if x.at.is_some() => {
                CALL.store(false, Ordering::Relaxed);
                DROP.store(false, Ordering::Relaxed);
                x.ended()
            }
            _ => Vec::new(),
        };
    }
    let called = CALL.load(Ordering::Relaxed);
    if j.is_none() && !called && !kept().every {
        return Vec::new();
    }
    let Some(left) = left else { return Vec::new() };
    let j = j.get_or_insert_with(|| {
        let to = match live.get(id::QT_DEST) {
            Value::Str(s) => s.clone(),
            _ => String::new(),
        };
        let v = crate::navigator::VIEW.lock().expect("nav view").clone();
        let p = crate::navigator::place_named("Stanton", &[&to], &[]).map(|p| p.1);
        let line = v.pos.zip(p);
        Jump { at: line.and_then(|(a, b)| cross_from(a, b, left)), line, to, since: Some(now), ..Default::default() }
    });
    j.step(left, now, called, DROP.load(Ordering::Relaxed), kept().lead, snap)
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
    fn step(&mut self, left: f64, now: std::time::Instant, called: bool, drop: bool, lead: f64, snap: &mut Snapshot) -> Vec<Act> {
        // The game doesn't send a new distance every time: the speed is from one change to the next.
        match self.last {
            Some((t, l)) if (l - left).abs() > 1.0 => {
                let dt = now.saturating_duration_since(t).as_secs_f64();
                if dt > 0.02 && l > left {
                    let v = (l - left) / dt;
                    self.speed = if self.speed > 0.0 { self.speed * 0.6 + v * 0.4 } else { v };
                }
                self.last = Some((now, left));
            }
            None => self.last = Some((now, left)),
            _ => {}
        }
        let Some((mid, enter, leave)) = self.at else {
            // Only worth a word when you asked for this jump.
            if !called {
                return Vec::new();
            }
            snap.put(id::NAV_BELT, Value::Str("Aaron Halo|This jump doesn't cross it|0".into()));
            return if std::mem::replace(&mut self.told, true) { Vec::new() } else { vec![Act::Say(format!("This jump to {} doesn't cross the Aaron Halo as far as I can tell.", if self.to.is_empty() { "there" } else { &self.to }))] };
        };
        // Where it is by now, between two distances from the game.
        let since = self.last.map_or(0.0, |(t, _)| now.saturating_duration_since(t).as_secs_f64().min(0.5));
        let here = left - self.speed * since;
        let secs = if self.speed > 1.0 { (here - mid) / self.speed } else { f64::MAX };
        let what = if self.dropping.is_some() {
            "Dropping out".to_owned()
        } else if here < leave {
            "Past it".to_owned()
        } else if here <= enter {
            if drop { "Dropping out" } else { "Drop out now" }.to_owned()
        } else {
            format!("{} at {:.2} Gm left", if drop { "I drop us out" } else { "Drop out" }, mid / 1e9)
        };
        snap.put(id::NAV_BELT, Value::Str(format!("Aaron Halo|{what}|{mid:.0}")));
        if let Some((t, at)) = self.dropping {
            return self.see_it_stop(now.saturating_duration_since(t).as_secs_f64(), at - left);
        }
        if !self.told && secs <= if drop { lead } else { 0.6 } {
            self.told = true;
            if here <= leave {
                return Vec::new();
            }
            if drop {
                self.dropping = Some((now, left));
                return vec![Act::Toggle];
            }
            return vec![Act::Shout(NOW)];
        }
        // Time enough to ask, hear the answer, and still give the warning.
        let under_way = self.since.is_some_and(|t| now.saturating_duration_since(t).as_secs_f64() > 1.0) && self.speed > 0.0;
        if !self.asked && under_way && secs > 18.0 {
            self.asked = true;
            if !drop {
                return vec![Act::Ask];
            }
        }
        if !self.warned && secs < 12.0 {
            self.warned = true;
            if secs > 5.0 {
                return vec![Act::Shout(if drop { SOON_ME } else { SOON })];
            }
        }
        Vec::new()
    }

    /// The drive was told to stop `t` seconds ago and the ship has gone `gone` metres since: still at
    /// full speed after a moment, the power goes; and if that doesn't do it either, it's yours.
    fn see_it_stop(&mut self, t: f64, gone: f64) -> Vec<Act> {
        let on = gone > self.speed * t * 0.6;
        if t > 0.7 && on && !self.cut {
            self.cut = true;
            return vec![Act::Cut];
        }
        if t > 3.0 && on && !self.gave_up {
            self.gave_up = true;
            return vec![Act::Shout(STUCK)];
        }
        Vec::new()
    }

    /// The jump is over: where that is, and how much sooner or later the drive has to be told next time.
    fn ended(self) -> Vec<Act> {
        let (Some((mid, ..)), Some((_, left)), Some((from, to))) = (self.at, self.last, self.line) else { return Vec::new() };
        let ours = self.dropping.is_some();
        if ours && !self.cut && self.speed > 1.0 {
            let late = (mid - left) / self.speed;
            tracing::info!("belt: out with {left:.0} m left, wanted {mid:.0}: {late:.2} s late");
            if late.abs() < 5.0 {
                let k = kept();
                keep(Kept { lead: (k.lead + late * 0.7).clamp(0.0, 4.0), ..k });
            }
        } else if ours {
            tracing::info!("belt: out with {left:.0} m left, wanted {mid:.0}; the power had to be cut");
        }
        // Told or not, a jump that ended nowhere near the belt has nothing to say about it.
        if !self.told {
            return Vec::new();
        }
        let whole = nc::dist(from, to);
        let t = 1.0 - left / whole.max(1.0);
        let p = [0, 1, 2].map(|i| from[i] + (to[i] - from[i]) * t);
        match band_at(p) {
            Some(b) => vec![Act::Say(format!("We're in the Aaron Halo, band {b}."))],
            None if ours => vec![Act::Say(if left < mid { "We're out, but a little past the belt." } else { "We're out, but a little short of the belt." }.into())],
            None => Vec::new(),
        }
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

    /// Flies Hurston to ArcCorp at 200,000 km/s; the game sends a distance every fifth tick. `yes`:
    /// the answer to the question; `stops`: how long after which order the drive lets go.
    fn fly(yes: bool, lead: f64, stops: impl Fn(&Act) -> Option<f64>) -> (Vec<(Act, f64)>, Jump, f64) {
        let whole = nc::dist(HURSTON, ARCCORP);
        let at = cross_from(HURSTON, ARCCORP, whole * 0.995);
        let t0 = std::time::Instant::now();
        let mut j = Jump { at, line: Some((HURSTON, ARCCORP)), to: "ArcCorp".into(), since: Some(t0), ..Default::default() };
        let (mut did, mut drop, mut out, mut sent) = (Vec::new(), false, f64::MAX, whole);
        let mut snap = Snapshot::empty();
        for k in 0..4000 {
            let s = f64::from(k) * 0.03;
            if s >= out {
                break;
            }
            let left = whole - 2e8 * s;
            if left <= 0.0 {
                break;
            }
            if k % 5 == 0 {
                sent = left;
            }
            for a in j.step(sent, t0 + std::time::Duration::from_secs_f64(s), true, drop, lead, &mut snap) {
                drop |= yes && a == Act::Ask;
                if let Some(d) = stops(&a) {
                    out = out.min(s + d);
                }
                did.push((a, left));
            }
        }
        (did, j, sent)
    }

    #[test]
    fn asks_and_then_calls_it() {
        assert!(cross_from(HURSTON, ARCCORP, nc::dist(HURSTON, ARCCORP) * 0.8).is_none(), "not where it thinks you were");
        let (mid, _, leave) = cross_from(HURSTON, ARCCORP, nc::dist(HURSTON, ARCCORP)).unwrap();
        // No, or no answer: she calls it, and leaves the drive alone.
        let (did, _, _) = fly(false, 0.3, |_| None);
        assert_eq!(did.iter().map(|d| d.0.clone()).collect::<Vec<_>>(), [Act::Ask, Act::Shout(SOON), Act::Shout(NOW)]);
        assert!(did[2].1 > leave && (did[2].1 - mid).abs() < 2e8, "{did:?}");
    }

    // Both change what's learned: one at a time.
    static TURN: Mutex<()> = Mutex::new(());

    #[test]
    fn drops_us_out_on_a_yes() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let (mid, enter, leave) = cross_from(HURSTON, ARCCORP, nc::dist(HURSTON, ARCCORP)).unwrap();
        let (did, j, left) = fly(true, 0.3, |a| (*a == Act::Toggle).then_some(0.3));
        assert_eq!(did.iter().map(|d| d.0.clone()).collect::<Vec<_>>(), [Act::Ask, Act::Shout(SOON_ME), Act::Toggle]);
        assert!(left < enter && left > leave && (left - mid).abs() < 6e7, "{left} for {mid}");
        assert_eq!(j.ended(), [Act::Say("We're in the Aaron Halo, band 5.".into())]);
        // The toggle does nothing: the power goes.
        let (did, _, _) = fly(true, 0.3, |a| (*a == Act::Cut).then_some(0.3));
        assert_eq!(did.last().unwrap().0, Act::Cut);
        // Nothing helps: it's said, once.
        let (did, _, _) = fly(true, 0.3, |_| None);
        assert_eq!(did[2..].iter().map(|d| d.0.clone()).collect::<Vec<_>>(), [Act::Toggle, Act::Cut, Act::Shout(STUCK)]);
    }

    #[test]
    fn learns_when_to_tell_the_drive() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        keep(Kept::default());
        // A drive that takes 1.2 s to let go: too late at first, on the mark after a few.
        let (mid, _, _) = cross_from(HURSTON, ARCCORP, nc::dist(HURSTON, ARCCORP)).unwrap();
        let mut off = Vec::new();
        for _ in 0..6 {
            let (_, mut j, left) = fly(true, kept().lead, |a| (*a == Act::Toggle).then_some(1.2));
            off.push((mid - left).abs() / 2e8);
            j.cut = false;
            let _ = j.ended();
        }
        assert!(off[0] > 0.6 && off[5] < 0.2, "{off:?}");
        keep(Kept::default());
    }
}
