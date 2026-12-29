//! Which part of a quantum jump you're in. The game says only that the drive is idle, engaging,
//! travelling or cooling down. The rest comes from what it does give: how far the drive has spooled
//! and calibrated before a jump and, during one, the distance left, whose rate of change is the
//! real speed. Every ship pulls away, holds its top speed, then slows for as long as it took to get
//! going. (The game's own speed reading stays at what the ship did before the jump.)

use std::collections::VecDeque;
use std::time::Instant;

use crate::fields_gen::id;
use crate::snapshot::Snapshot;
use crate::wire::Value;

pub const SPOOLING: u8 = 1;
/// Spooled, not lined up with anything yet.
pub const SPOOLED: u8 = 2;
pub const CALIBRATING: u8 = 3;
pub const READY: u8 = 4;
pub const ENGAGING: u8 = 5;
pub const SPEEDING_UP: u8 = 6;
pub const CRUISING: u8 = 7;
pub const SLOWING: u8 = 8;
/// Travelling, and the distance doesn't say which part.
pub const TRAVELLING: u8 = 9;
pub const ARRIVED: u8 = 10;
/// Out of quantum short of where you were going.
pub const DROPPED: u8 = 11;
pub const COOLING: u8 = 12;

/// "Arrived" stays up this long.
const ARRIVED_S: f64 = 4.0;

#[derive(Default)]
pub struct Stages {
    t0: Option<Instant>,
    state: u8,
    stage: u8,
    /// Seconds and metres left, the last couple of seconds of them.
    left: VecDeque<(f64, f64)>,
    speeds: VecDeque<(f64, f64)>,
    /// A change waiting to be believed: which, since when.
    maybe: (u8, f64),
    total: f64,
    /// When this jump began, and how long it took to reach its top speed.
    began: f64,
    up: f64,
    eta: f32,
    over: Option<(f64, u8)>,
    spool: f32,
    spool_up: f64,
}

fn f(s: &Snapshot, i: u16) -> Option<f32> {
    match s.get(i) {
        Value::F32(v) if v.is_finite() => Some(*v),
        _ => None,
    }
}

impl Stages {
    pub fn apply(&mut self, snap: &mut Snapshot, now: Instant) {
        let t = now.duration_since(*self.t0.get_or_insert(now)).as_secs_f64();
        let state = match snap.get(id::QT_STATE) {
            Value::U8(v) if matches!(snap.get(id::VEH_PRESENT), Value::Bool(true)) => *v,
            _ => 0,
        };
        let was = std::mem::replace(&mut self.state, state);
        let mut speed = None;
        if state == 4 {
            if was != 4 {
                self.left.clear();
                self.speeds.clear();
                self.over = None;
                self.maybe = (0, t);
                (self.total, self.began, self.up) = (0.0, t, 0.0);
                // Seen from its start: it's pulling away. Else (StarScreen has just started) not known yet.
                self.stage = if was != 0 { SPEEDING_UP } else { TRAVELLING };
            }
            self.eta = f(snap, id::QT_ETA).unwrap_or(self.eta);
            speed = self.travel(f(snap, id::QT_REMAINING).map(f64::from), t);
        } else {
            if was == 4 {
                let left = self.left.back().map_or(0.0, |x| x.1);
                self.over = Some((t, if self.eta < 3.0 || (self.total > 0.0 && left < self.total * 0.02) { ARRIVED } else { DROPPED }));
            }
            self.stage = self.before(state, f(snap, id::QT_SPOOL).unwrap_or(0.0), f(snap, id::QT_CALIB).unwrap_or(0.0), t);
        }
        snap.put(id::QT_STAGE, if self.stage == 0 { Value::Absent } else { Value::U8(self.stage) });
        snap.put(id::QT_SPEED, speed.map_or(Value::Absent, |v| Value::F32(v as f32)));
    }

    fn before(&mut self, state: u8, spool: f32, calib: f32, t: f64) -> u8 {
        if spool > self.spool + 0.0005 {
            self.spool_up = t;
        }
        self.spool = spool;
        if state == 3 {
            self.over = None;
            return ENGAGING;
        }
        if let Some((at, how)) = self.over {
            if t - at < ARRIVED_S && state != 0 {
                return how;
            }
            self.over = None;
        }
        match state {
            5 => COOLING,
            2 if spool < 0.99 => if spool > 0.005 && t - self.spool_up < 2.0 { SPOOLING } else { 0 },
            2 if calib >= 0.99 => READY,
            2 if calib > 0.005 => CALIBRATING,
            2 => SPOOLED,
            _ => 0,
        }
    }

    /// The speed now, m/s, and from how it changes over two seconds, the stage.
    fn travel(&mut self, left: Option<f64>, t: f64) -> Option<f64> {
        let left = left?;
        self.total = self.total.max(left);
        self.left.push_back((t, left));
        while self.left.len() > 2 && t - self.left[1].0 >= 1.0 {
            self.left.pop_front();
        }
        let a = self.left[0];
        if t - a.0 < 0.8 {
            return None;
        }
        let v = (a.1 - left).max(0.0) / (t - a.0);
        self.speeds.push_back((t, v));
        while self.speeds.len() > 2 && t - self.speeds[1].0 >= 2.0 {
            self.speeds.pop_front();
        }
        let b = self.speeds[0];
        if t - b.0 >= 1.5 {
            let k = v / b.1.max(1.0);
            // The distance stands still: a jump someone else is flying, or one the game says little of.
            let now = if v < 1.0 && b.1 < 1.0 { TRAVELLING } else if k > 1.05 { SPEEDING_UP } else if k < 0.95 { SLOWING } else { CRUISING };
            if self.maybe.0 != now {
                self.maybe = (now, t);
            }
            // (The top of a short jump, between speeding up and slowing down, isn't a cruise; and a
            // hiccup in the readings on a long one isn't the end of it. The end is due once the time
            // left is about what it took to get going.)
            let due = self.up > 0.0 && f64::from(self.eta) <= self.up * 1.3 + 2.0;
            if t - self.maybe.1 >= if now == CRUISING && self.stage != SLOWING { 1.5 } else if (self.stage == CRUISING && !due) || self.stage == SLOWING { 2.5 } else { 0.3 } {
                if now == CRUISING && self.stage == SPEEDING_UP {
                    self.up = self.maybe.1 - self.began;
                }
                self.stage = now;
            }
        }
        (v >= 1.0).then_some(v)
    }
}

/// What your companion says as each part begins (fixed lines, made once in the voice).
type Lines = (&'static str, &'static [&'static str]);
fn lines(stage: u8) -> Option<Lines> {
    Some(match stage {
        SPOOLING => ("qt_spooling", &["Spooling the quantum drive.", "Quantum drive's spooling up.", "Drive's charging."]),
        SPOOLED => ("qt_spooled", &["Drive's spooled. Line us up.", "Spooled. Point us at it.", "We're charged. Line up the jump."]),
        CALIBRATING => ("qt_calibrating", &["Calibrating.", "Calibrating. Hold her steady.", "Locking on."]),
        READY => ("qt_ready", &["Ready to jump.", "Calibrated. Ready when you are.", "We're good to jump."]),
        SPEEDING_UP => ("qt_speeding", &["Engaged. Speeding up.", "We're off. Picking up speed.", "In quantum, and speeding up."]),
        CRUISING => ("qt_cruising", &["Cruising.", "Top speed. We're cruising.", "At cruise."]),
        SLOWING => ("qt_slowing", &["Slowing down.", "Coming off cruise. Slowing down.", "Slowing for arrival."]),
        DROPPED => ("qt_dropped", &["We've dropped out early.", "Out of quantum, and short of it.", "That's us out early."]),
        COOLING => ("qt_cooling", &["Drive's cooling down.", "Letting the drive cool.", "Quantum drive cooling."]),
        _ => return None,
    })
}

/// When to call a part out. The drive goes back and forth between lining up and calibrating as the
/// nose swings about, so what comes before a jump is said once for each jump. A short hop is over
/// before three calls would be.
#[derive(Default)]
pub struct Caller {
    stage: u8,
    since: Option<Instant>,
    /// This part has been called, or isn't going to be.
    done: bool,
    /// Parts said since the last jump, a bit each.
    said: u16,
    short: bool,
    last: Option<Instant>,
    out_at: Option<Instant>,
}

const SHORT_S: f32 = 25.0;

impl Caller {
    /// `idle`: she isn't busy talking or listening.
    pub fn tick(&mut self, snap: &Snapshot, idle: bool, now: Instant) -> Option<Lines> {
        let stage = match snap.get(id::QT_STAGE) {
            Value::U8(v) => *v,
            _ => 0,
        };
        let secs = |t: Option<Instant>| t.map_or(f32::MAX, |t| now.duration_since(t).as_secs_f32());
        if stage != self.stage || self.since.is_none() {
            let first = self.since.is_none();
            let was = std::mem::replace(&mut self.stage, stage);
            self.since = Some(now);
            // (Already under way when StarScreen started: nothing to announce.)
            self.done = first || (stage < ENGAGING && self.said & 1 << stage != 0);
            if (SPEEDING_UP..=TRAVELLING).contains(&stage) && !(SPEEDING_UP..=TRAVELLING).contains(&was) {
                self.said = 0;
                self.short = f(snap, id::QT_ETA).is_some_and(|e| e < SHORT_S);
            }
            // Charging again after a jump: all of it is news again.
            if stage == SPOOLING && self.said >> SPEEDING_UP != 0 {
                self.said = 0;
                self.done = first;
            }
            if matches!(stage, ARRIVED | DROPPED) {
                self.out_at = Some(now);
            }
        }
        let held = secs(self.since);
        // The drive has been off for a while: the next jump starts afresh.
        if stage == 0 && held > 30.0 {
            self.said = 0;
        }
        if self.done {
            return None;
        }
        let (after, skip) = match stage {
            SPOOLING => (1.0, secs(self.out_at) < 20.0),
            // Only as news of a charge just finished, not each time the nose leaves the mark.
            SPOOLED => (2.0, self.said >> SPOOLING & 1 == 0 || self.said >> CALIBRATING != 0),
            CALIBRATING => (1.0, secs(self.out_at) < 20.0 || self.said >> READY != 0),
            READY => (0.5, secs(self.out_at) < 20.0),
            SPEEDING_UP => (0.8, self.short),
            CRUISING | SLOWING => (0.2, self.short),
            _ => (0.3, false),
        };
        // Too late to be news.
        if skip || held > after + 4.0 {
            self.done = true;
            return None;
        }
        if held < after || !idle || secs(self.last) < 2.5 {
            return None;
        }
        let l = lines(stage)?;
        self.done = true;
        self.said |= 1 << stage;
        self.last = Some(now);
        Some(l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs through (stage, seconds) and gives the parts called out.
    fn calls(c: &mut Caller, t0: Instant, at: &mut f64, eta: f32, run: &[(u8, f64)], idle: bool) -> Vec<&'static str> {
        let mut said = Vec::new();
        for (stage, secs) in run {
            let end = *at + secs;
            while *at < end {
                let mut s = Snapshot::empty();
                s.put(id::QT_STAGE, Value::U8(*stage));
                s.put(id::QT_ETA, Value::F32(eta));
                said.extend(c.tick(&s, idle, t0 + Duration::from_secs_f64(*at)).map(|l| l.0));
                *at += 0.1;
            }
        }
        said
    }

    #[test]
    fn each_part_is_called_once_a_jump() {
        let (t0, mut at) = (Instant::now(), 0.0);
        let mut c = Caller::default();
        // The nose swings on and off the mark: said once.
        let before = [(0, 5.0), (SPOOLING, 9.0), (SPOOLED, 20.0), (CALIBRATING, 2.0), (SPOOLED, 6.0), (CALIBRATING, 5.0), (READY, 4.0), (SPOOLED, 3.0), (CALIBRATING, 5.0), (READY, 3.0), (ENGAGING, 0.6)];
        assert_eq!(calls(&mut c, t0, &mut at, 0.0, &before, true), ["qt_spooling", "qt_spooled", "qt_calibrating", "qt_ready"]);
        let trip = [(SPEEDING_UP, 40.0), (CRUISING, 300.0), (SLOWING, 38.0), (ARRIVED, 4.0), (COOLING, 9.0), (SPOOLED, 5.0)];
        assert_eq!(calls(&mut c, t0, &mut at, 400.0, &trip, true), ["qt_speeding", "qt_cruising", "qt_slowing", "qt_cooling"]);
        // Still charged after it: only that it's ready. A short hop isn't talked through.
        assert_eq!(calls(&mut c, t0, &mut at, 0.0, &[(SPOOLED, 20.0), (CALIBRATING, 5.0), (READY, 4.0), (ENGAGING, 0.6)], true), ["qt_ready"]);
        assert_eq!(calls(&mut c, t0, &mut at, 16.0, &[(SPEEDING_UP, 9.0), (SLOWING, 8.0), (ARRIVED, 4.0)], true), [] as [&str; 0]);
        // Charging again: from the start.
        assert_eq!(calls(&mut c, t0, &mut at, 0.0, &[(0, 25.0), (SPOOLING, 6.0), (SPOOLED, 6.0), (CALIBRATING, 4.0)], true), ["qt_spooling", "qt_spooled", "qt_calibrating"]);
    }

    #[test]
    fn not_over_her_own_words_nor_late() {
        let (t0, mut at) = (Instant::now(), 0.0);
        let mut c = Caller::default();
        assert_eq!(calls(&mut c, t0, &mut at, 0.0, &[(0, 3.0), (READY, 10.0)], false), [] as [&str; 0]);
        assert_eq!(calls(&mut c, t0, &mut at, 0.0, &[(READY, 10.0)], true), [] as [&str; 0]);
        // StarScreen started mid-jump.
        let mut c = Caller::default();
        assert_eq!(calls(&mut c, t0, &mut at, 100.0, &[(CRUISING, 10.0), (SLOWING, 10.0)], true), ["qt_slowing"]);
        for s in 0..=12 {
            assert!(lines(s).is_none_or(|l| l.1.len() == 3));
        }
    }
    use std::time::Duration;

    fn snap(state: u8, spool: f32, calib: f32, left: Option<f64>, eta: f32) -> Snapshot {
        let mut s = Snapshot::empty();
        s.put(id::VEH_PRESENT, Value::Bool(true));
        s.put(id::QT_STATE, Value::U8(state));
        s.put(id::QT_SPOOL, Value::F32(spool));
        s.put(id::QT_CALIB, Value::F32(calib));
        if let Some(l) = left {
            s.put(id::QT_REMAINING, Value::F32(l as f32));
            s.put(id::QT_ETA, Value::F32(eta));
        }
        s
    }

    /// A jump the way a ship flies it: `up` seconds to `top` m/s, a cruise, and as long to slow down.
    fn jump(q: &mut Stages, t0: Instant, from: &mut f64, up: f64, cruise: f64, top: f64) -> Vec<(u8, f64)> {
        let whole = up * 2.0 + cruise;
        let v = |t: f64| if t < up { top * t / up } else if t < up + cruise { top } else { top * ((whole - t) / up).max(0.0) };
        let mut left = top * (up + cruise);
        let (mut seen, mut t): (Vec<(u8, f64)>, f64) = (Vec::new(), 0.0);
        while t < whole {
            let mut s = snap(4, 1.0, 1.0, Some(left), (whole - t) as f32);
            q.apply(&mut s, t0 + Duration::from_secs_f64(*from + t));
            if let Value::U8(g) = s.get(id::QT_STAGE) {
                if seen.last().is_none_or(|x| x.0 != *g) {
                    seen.push((*g, t));
                }
            }
            if let (Value::F32(got), true) = (s.get(id::QT_SPEED), t > up + 1.5 && t < up + cruise) {
                assert!((f64::from(*got) / top - 1.0).abs() < 0.03, "{got}");
            }
            left -= v(t) * 0.05;
            t += 0.05;
        }
        *from += whole;
        seen
    }

    fn at(q: &mut Stages, t0: Instant, t: f64, mut s: Snapshot) -> u8 {
        q.apply(&mut s, t0 + Duration::from_secs_f64(t));
        match s.get(id::QT_STAGE) {
            Value::U8(v) => *v,
            _ => 0,
        }
    }

    #[test]
    fn every_stage_of_a_jump() {
        let (mut q, t0) = (Stages::default(), Instant::now());
        assert_eq!(at(&mut q, t0, 0.0, snap(2, 0.0, 0.0, None, 0.0)), 0);
        assert_eq!(at(&mut q, t0, 1.0, snap(2, 0.3, 0.0, None, 0.0)), SPOOLING);
        assert_eq!(at(&mut q, t0, 2.0, snap(2, 1.0, 0.0, None, 0.0)), SPOOLED);
        assert_eq!(at(&mut q, t0, 3.0, snap(2, 1.0, 0.4, None, 0.0)), CALIBRATING);
        assert_eq!(at(&mut q, t0, 4.0, snap(2, 1.0, 1.0, None, 0.0)), READY);
        assert_eq!(at(&mut q, t0, 5.0, snap(3, 1.0, 1.0, None, 0.0)), ENGAGING);
        let mut t = 5.5;
        let s = jump(&mut q, t0, &mut t, 40.0, 60.0, 2.51e8);
        assert_eq!(s.iter().map(|x| x.0).collect::<Vec<_>>(), [SPEEDING_UP, CRUISING, SLOWING]);
        assert!((s[1].1 - 40.0).abs() < 5.0 && (s[2].1 - 100.0).abs() < 5.0, "{s:?}");
        assert_eq!(at(&mut q, t0, t, snap(2, 1.0, 1.0, None, 0.0)), ARRIVED);
        assert_eq!(at(&mut q, t0, t + 1.0, snap(5, 0.0, 0.0, None, 0.0)), ARRIVED);
        assert_eq!(at(&mut q, t0, t + 5.0, snap(5, 0.5, 0.0, None, 0.0)), COOLING);
        // A short hop never cruises.
        t += 10.0;
        at(&mut q, t0, t, snap(3, 1.0, 1.0, None, 0.0));
        let s = jump(&mut q, t0, &mut t, 9.0, 0.0, 1.5e8);
        assert_eq!(s.iter().map(|x| x.0).collect::<Vec<_>>(), [SPEEDING_UP, SLOWING]);
    }

    #[test]
    fn when_little_is_known() {
        // StarScreen started during a jump: said once it's clear.
        let (mut q, t0) = (Stages::default(), Instant::now());
        assert_eq!(at(&mut q, t0, 0.0, snap(4, 1.0, 1.0, Some(5e9), 20.0)), TRAVELLING);
        // No distance, or one that stands still.
        for t in 1..200 {
            assert_eq!(at(&mut q, t0, f64::from(t) * 0.1, snap(4, 1.0, 1.0, Some(5e9), 20.0)), TRAVELLING);
        }
        // Out of it far from the end.
        assert_eq!(at(&mut q, t0, 20.0, snap(2, 1.0, 1.0, None, 0.0)), DROPPED);
        // On foot: nothing.
        assert_eq!(at(&mut q, t0, 21.0, Snapshot::empty()), 0);
    }
}
