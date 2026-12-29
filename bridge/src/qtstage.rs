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

#[cfg(test)]
mod tests {
    use super::*;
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
