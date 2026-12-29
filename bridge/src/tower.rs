//! "Call ATC" from too far out does nothing: the game says neither yes nor no. Its log does show
//! when traffic control takes the call, so where it doesn't, StarScreen keeps calling as you get
//! closer, says so once, and stops as soon as they answer.

use std::time::{Duration, Instant};

use crate::fields_gen::id;
use crate::gamelog::LogEvent;
use crate::snapshot::Snapshot;
use crate::wire::Value;

pub const HAIL: &str = "v_atc_request";
/// They answer within a third of a second; the log is read about once a second.
const WAIT: Duration = Duration::from_secs(4);
const AGAIN: Duration = Duration::from_secs(8);
const ENOUGH: Duration = Duration::from_secs(120);

#[derive(Debug, PartialEq)]
pub enum Do {
    Press,
    Say(&'static str),
}

#[derive(Default)]
pub struct Tower {
    /// A call was seen to be answered since StarScreen started or the log began: it can be told.
    /// Without that (no log, or a game update that words it differently) nothing is repeated.
    heard: bool,
    /// When you asked, and when it last called.
    asked: Option<(Instant, Instant)>,
    told: bool,
}

impl Tower {
    pub fn hear(&mut self, e: &LogEvent) {
        if matches!(e, LogEvent::TowerAnswered { .. }) {
            self.heard = true;
            self.asked = None;
        }
    }

    /// "Call ATC" was said, and is on its way to the game.
    pub fn ask(&mut self, now: Instant) {
        self.asked = Some((now, now));
        self.told = false;
    }

    pub fn tick(&mut self, s: &Snapshot, now: Instant) -> Vec<Do> {
        let Some((asked, last)) = self.asked else { return Vec::new() };
        let is = |i: u16, v: bool| matches!(s.get(i), Value::Bool(x) if *x == v);
        let flying = is(id::VEH_PRESENT, true) && matches!(s.get(id::LOCOMOTION), Value::U8(3)) && !is(id::LANDED, true) && !matches!(s.get(id::QT_STATE), Value::U8(4));
        if !self.heard || !flying {
            self.asked = None;
            return Vec::new();
        }
        if now.duration_since(asked) > ENOUGH {
            self.asked = None;
            return vec![Do::Say("Traffic control still isn't answering, so I've stopped calling.")];
        }
        if now.duration_since(last) < if self.told { AGAIN } else { WAIT } {
            return Vec::new();
        }
        self.asked = Some((asked, now));
        let mut out = vec![Do::Press];
        if !self.told {
            self.told = true;
            out.push(Do::Say("No answer from traffic control yet. I'll keep calling as we get closer."));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flying() -> Snapshot {
        let mut s = Snapshot::empty();
        s.put(id::VEH_PRESENT, Value::Bool(true));
        s.put(id::LOCOMOTION, Value::U8(3));
        s.put(id::LANDED, Value::Bool(false));
        s
    }
    /// The line of 29 December, with the numbers changed.
    fn answer() -> LogEvent {
        let l = "<2026-12-29T06:25:58.333Z> [Notice] <Connection Flow> CSCCommsComponent::DoEstablishCommunicationCommon: Update bubble created for communication connection '1' on channel '4152098147' for Jade [2] to track their communication partner ATC_DataManager_Port-001 [3] [Team_CoreGameplayFeatures][Comms]";
        crate::gamelog::parse_line(l).expect("read")
    }

    #[test]
    fn it_calls_until_they_answer() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let (mut t, s) = (Tower::default(), flying());
        t.hear(&answer());
        t.ask(t0);
        assert!(t.tick(&s, at(3)).is_empty());
        assert!(matches!(t.tick(&s, at(5))[..], [Do::Press, Do::Say(_)]));
        assert!(t.tick(&s, at(9)).is_empty());
        assert_eq!(t.tick(&s, at(14)), [Do::Press], "said once");
        t.hear(&answer());
        assert!(t.tick(&s, at(30)).is_empty(), "answered");
        // Never for ever.
        t.ask(at(100));
        let n = (101..400).flat_map(|k| t.tick(&s, at(k))).filter(|d| *d == Do::Press).count();
        assert!((10..18).contains(&n), "{n}");
    }

    #[test]
    fn it_doesnt_pester() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        // No answer was ever seen in the log: it can't tell, so it leaves it at one call.
        let mut t = Tower::default();
        t.ask(t0);
        assert!(t.tick(&flying(), at(5)).is_empty() && t.tick(&flying(), at(20)).is_empty());
        // Landed, out of the seat, or jumping away.
        for (i, v) in [(id::LANDED, Value::Bool(true)), (id::VEH_PRESENT, Value::Bool(false)), (id::QT_STATE, Value::U8(4))] {
            t.hear(&answer());
            t.ask(t0);
            let mut s = flying();
            s.put(i, v);
            assert!(t.tick(&s, at(5)).is_empty() && t.tick(&flying(), at(20)).is_empty());
        }
        // Someone else on the line isn't the tower.
        let l = "<2026-12-29T06:25:58.366Z> [Notice] <Connection Flow> CSCCommsComponent::DoEstablishCommunicationCommon: Update bubble created for communication connection '8' on channel '0' for Jade [2] to track their communication partner AImodule_Comms [3] [Team_CoreGameplayFeatures][Comms]";
        assert!(crate::gamelog::parse_line(l).is_none());
    }
}
