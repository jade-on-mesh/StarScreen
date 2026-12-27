//! What needs your attention, in one list (the ALERTS page): everything behind the hazard stripe
//! (threat.rs), plus shields left off, quantum fuel and a contract's last ten minutes, each with
//! what to do about it. What has passed stays below with its time. A new alert can put the page on
//! your main or centre panel for two minutes (coord.rs), and warnings can be kept quiet for five.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::fields_gen::id;
use crate::navigator::Target;
use crate::snapshot::Snapshot;
use crate::threat::Item;
use crate::wire::{truncate_utf8, Value};

/// Lines of each kind on the page.
const ROWS: usize = 5;
/// How long the page stays on a panel it took over.
pub const TAKE_S: u64 = 120;
/// How long "Quiet 5 min" lasts.
const QUIET: Duration = Duration::from_secs(300);
/// The same alert isn't news again until it has been away this long.
const AGAIN: Duration = Duration::from_secs(120);

/// What a row's button does.
pub mod fix {
    pub const NONE: u8 = 0;
    pub const SHIELDS_ON: u8 = 1;
    pub const TO_FUEL: u8 = 2;
    pub const TO_MED: u8 = 3;
    pub const ON_THE_WAY: u8 = 4;
    pub const PAGE_SHIP: u8 = 10;
    pub const PAGE_MISSION: u8 = 11;
    pub const QUIET: u8 = 20;
    pub const READ: u8 = 21;
}

// ---- The setting: does the page take a panel over, and which ----------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Take {
    #[serde(default)]
    pub on: bool,
    /// The panel in the centre of the wall, not the main one.
    #[serde(default)]
    pub centre: bool,
}
pub static TAKE: Mutex<Take> = Mutex::new(Take { on: false, centre: false });

/// The panel it would take over now, for the app: its port, and whether that's the one asked for.
pub static PANEL: Mutex<Option<(String, bool)>> = Mutex::new(None);

pub fn load(dir: &Path) {
    if let Some(t) = std::fs::read(dir.join("alerts.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
        *TAKE.lock().expect("take") = t;
    }
}
pub fn set_take(dir: &Path, t: Take) {
    *TAKE.lock().expect("take") = t;
    let _ = std::fs::write(dir.join("alerts.json"), serde_json::to_vec(&t).unwrap_or_default());
}

// ---- Quiet ------------------------------------------------------------------------------------

static QUIET_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

pub fn quiet_left(now: Instant) -> Option<Duration> {
    QUIET_UNTIL.lock().expect("quiet").and_then(|t| t.checked_duration_since(now)).filter(|d| !d.is_zero())
}
pub fn set_quiet(on: bool, now: Instant) {
    *QUIET_UNTIL.lock().expect("quiet") = on.then(|| now + QUIET);
}
/// Whether a spoken warning may be said now: a missile and the ground always are.
pub fn may_say(text: &str, now: Instant) -> bool {
    quiet_left(now).is_none() || text.contains("missile") || text.starts_with("Terrain")
}

// ---- The list ---------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Live {
    item: Item,
    since: Instant,
    last: Instant,
}

#[derive(Default)]
pub struct Alerts {
    now: Vec<Live>,
    past: VecDeque<(String, String, Instant)>,
    /// When each was last there, and whether it was a danger then.
    told: HashMap<&'static str, (Instant, bool)>,
    shields_off: Option<Instant>,
    crime: Option<i32>,
    refined: Option<i32>,
    near: HashMap<u8, (Instant, Option<(Target, String, String)>)>,
}

fn i(s: &Snapshot, k: u16) -> Option<i32> {
    match s.get(k) {
        Value::I32(v) => Some(*v),
        Value::U8(v) => Some(*v as i32),
        _ => None,
    }
}
fn f(s: &Snapshot, k: u16) -> Option<f32> {
    match s.get(k) {
        Value::F32(v) if v.is_finite() => Some(*v),
        _ => None,
    }
}
fn is(s: &Snapshot, k: u16, v: bool) -> bool {
    matches!(s.get(k), Value::Bool(x) if *x == v)
}
fn text(s: &Snapshot, k: u16) -> &str {
    match s.get(k) {
        Value::Str(v) => v,
        _ => "",
    }
}

const SHIP_KEYS: &[&str] = &["missile", "radar", "fire", "shields", "shields_off", "hull", "h2", "qt"];

/// A cause that flickers (a lock, hits, shields under fire) keeps its row this long.
fn linger(key: &str) -> Duration {
    Duration::from_secs(if matches!(key, "fire" | "shields") { 10 } else { 3 })
}
/// Gauges settle this long before they're news: they read anything as a ship powers up.
fn settle(i: &Item) -> Duration {
    Duration::from_secs(match i.key {
        "hull" | "h2" | "qt" | "shields" => 5,
        _ if i.danger => 0,
        _ => 1,
    })
}

fn span(d: Duration) -> String {
    let s = d.as_secs().max(1);
    if s < 90 { format!("{s} s") } else { format!("{} min", (s + 30) / 60) }
}

/// How it reads once it's over ("" says nothing).
fn over(l: &Live) -> String {
    let t = span(l.last.duration_since(l.since));
    match l.item.key {
        "missile" => format!("Missile lock, {t}"),
        "radar" => format!("Radar warning, {t}"),
        "fire" => format!("Under fire, {t}"),
        "shields" => "Shields back up".into(),
        "shields_off" => "Shields back on".into(),
        "hull" => "Hull repaired".into(),
        "h2" | "qt" => "Refuelled".into(),
        "health" => "Health back up".into(),
        "air" => "Air is fine again".into(),
        "temp" => "Temperature is fine again".into(),
        "food" => "Had something to eat".into(),
        "water" => "Had something to drink".into(),
        _ => String::new(),
    }
}

impl Alerts {
    /// Something that happened, for the lower list.
    pub fn note(&mut self, clock: &str, what: &str, now: Instant) {
        if what.is_empty() {
            return;
        }
        // The same again within a minute (shields up and down in a fight): one line, its time moved on.
        if let Some(k) = self.past.iter().position(|p| p.1 == what && now.duration_since(p.2) < Duration::from_secs(60)) {
            self.past.remove(k);
        }
        self.past.push_front((clock.to_owned(), what.to_owned(), now));
        self.past.truncate(ROWS);
    }

    /// The nearest place with a service, looked up at most every 15 seconds.
    fn nearest(&mut self, want: u8, now: Instant) -> Option<(Target, String, String)> {
        if let Some((at, p)) = self.near.get(&want) {
            if now.duration_since(*at) < Duration::from_secs(15) {
                return p.clone();
            }
        }
        let p = crate::services::sites().and_then(|s| crate::navigator::nearest_place(want, &s));
        self.near.insert(want, (now, p.clone()));
        p
    }

    /// Where a row's button leads.
    pub fn place(&mut self, op: u8, now: Instant) -> Option<Target> {
        let want = match op {
            fix::TO_FUEL => crate::services::FUEL,
            fix::TO_MED => crate::services::HEAL,
            _ => return None,
        };
        self.nearest(want, now).map(|p| p.0)
    }

    /// Works out the list and writes it into `snap`. `dest`: where NAV leads now. Returns an alert
    /// that's news, if there is one.
    pub fn tick(&mut self, snap: &mut Snapshot, threats: &[Item], dest: Option<Target>, clock: &str, now: Instant) -> Option<String> {
        let playing = is(snap, id::ACTOR_PRESENT, true) && f(snap, id::HP).is_none_or(|h| h > 0.0);
        let in_ship = is(snap, id::VEH_PRESENT, true);
        let mut items: Vec<Item> = if playing { threats.to_vec() } else { Vec::new() };

        // Flying with the shield generator off, for a while: not as you power up or land.
        let off = playing && in_ship && is(snap, id::PWR_SHIELD_GEN, false) && is(snap, id::PWR_PLANTS, true) && is(snap, id::PWR_ENGINES, true) && is(snap, id::LANDED, false) && i(snap, id::VEH_TYPE).is_none_or(|t| t == 1);
        if off {
            if now.duration_since(*self.shields_off.get_or_insert(now)) >= Duration::from_secs(20) {
                items.push(Item { key: "shields_off", danger: false, title: "Shields are off".into(), note: "The shield generator is switched off".into() });
            }
        } else {
            self.shields_off = None;
        }
        if playing && in_ship && !is(snap, id::PWR_PLANTS, false) {
            let note = "Refuel at a station or landing pad".to_owned();
            let jumps = f(snap, id::QT_JUMPS_LEFT).filter(|j| *j < 2.0);
            if let Some(j) = jumps {
                let title = if j < 1.0 { "Quantum fuel: under one jump".into() } else { "Quantum fuel for 1 more jump".to_owned() };
                items.push(Item { key: "qt", danger: false, title, note });
            } else if let Some(q) = f(snap, id::QT_FUEL).filter(|q| *q > 0.0 && *q <= 0.1) {
                items.push(Item { key: "qt", danger: false, title: format!("Quantum fuel {:.0}%", (q * 100.0).max(1.0)), note });
            }
        }
        if let (true, Value::I64(end), Value::I64(t)) = (playing, snap.get(id::CONTRACT_ENDS_MS).clone(), snap.get(id::GAME_TIME_MS).clone()) {
            let left = (end - t) / 1000;
            if end > 0 && (1..=600).contains(&left) {
                let title = if left < 60 { "Contract ends in under a minute".into() } else { format!("Contract ends in {} min", left / 60) };
                items.push(Item { key: "contract", danger: false, title, note: text(snap, id::CONTRACT_TITLE).to_owned() });
            }
        }

        // What's there now, and what has gone.
        for it in items {
            match self.now.iter_mut().find(|l| l.item.key == it.key) {
                Some(l) => (l.item, l.last) = (it, now),
                None => self.now.push(Live { item: it, since: now, last: now }),
            }
        }
        let (stay, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.now).into_iter().partition(|l| now.duration_since(l.last) < linger(l.item.key) && playing && (in_ship || !SHIP_KEYS.contains(&l.item.key)));
        self.now = stay;
        for l in gone {
            // Out of the ship, its fuel and hull are no longer yours to mend: nothing was "repaired".
            let left_ship = !in_ship && !matches!(l.item.key, "missile" | "radar" | "fire");
            if playing && !(left_ship && SHIP_KEYS.contains(&l.item.key)) && now.duration_since(l.since) >= settle(&l.item) {
                self.note(clock, &over(&l), now);
            }
        }
        self.now.sort_by_key(|l| (!l.item.danger, l.since));

        // Passing events.
        if let Some(c) = i(snap, id::CRIMESTAT) {
            if self.crime.is_some_and(|was| c > was) {
                self.note(clock, &format!("CrimeStat {c}"), now);
            }
            self.crime = Some(c);
        }
        if let Some(n) = i(snap, id::REF_SEQ) {
            if self.refined.is_some_and(|was| n != was) && !text(snap, id::REF_LAST).is_empty() {
                let what = format!("Refinery ready: {}", text(snap, id::REF_LAST));
                self.note(clock, &what, now);
            }
            self.refined = Some(n);
        }

        // News: here long enough to be real, and not the same as a moment ago.
        let mut news = None;
        for l in &self.now {
            if now.duration_since(l.since) < settle(&l.item) {
                continue;
            }
            let known = self.told.get(l.item.key).is_some_and(|(at, danger)| now.duration_since(*at) < AGAIN && (*danger || !l.item.danger));
            if !known && news.is_none() {
                news = Some(l.item.title.clone());
            }
            let worse = l.item.danger || (known && self.told.get(l.item.key).is_some_and(|t| t.1));
            self.told.insert(l.item.key, (now, worse));
        }

        self.publish(snap, dest, now);
        news
    }

    fn publish(&mut self, snap: &mut Snapshot, dest: Option<Target>, now: Instant) {
        let shown: Vec<Item> = self.now.iter().take(ROWS).map(|l| l.item.clone()).collect();
        for k in 0..ROWS as u16 {
            let (mut a, mut b) = (Value::Absent, Value::Absent);
            if let Some(it) = shown.get(k as usize) {
                let mut note = it.note.clone();
                let mut fix = match it.key {
                    "shields_off" => fix::SHIELDS_ON,
                    "hull" => fix::PAGE_SHIP,
                    "contract" => fix::PAGE_MISSION,
                    _ => fix::NONE,
                };
                let to = match it.key {
                    "h2" | "qt" => Some((fix::TO_FUEL, crate::services::FUEL, "Refuel at")),
                    "health" => Some((fix::TO_MED, crate::services::HEAL, "Med bay:")),
                    _ => None,
                };
                if let Some((op, want, words)) = to {
                    if let Some((t, name, far)) = self.nearest(want, now) {
                        note = format!("{words} {name}, {far}");
                        fix = if dest == Some(t) { fix::ON_THE_WAY } else { op };
                    }
                }
                a = Value::Str(truncate_utf8(&format!("{}|{fix}|{}", if it.danger { 2 } else { 1 }, it.title), 63).to_owned());
                b = Value::Str(truncate_utf8(&note, 63).to_owned());
            }
            snap.put(id::ALERT_0 + k, a);
            snap.put(id::ALERT_NOTE_0 + k, b);
            let p = self.past.get(k as usize).map_or(Value::Absent, |(at, what, _)| Value::Str(truncate_utf8(&format!("{at}|{what}"), 63).to_owned()));
            snap.put(id::ALERT_PAST_0 + k, p);
        }
        snap.put(id::ALERT_QUIET, quiet_left(now).map_or(Value::Absent, |d| Value::I32(d.as_secs() as i32 + 1)));
    }
}

/// "What's wrong?", spoken: the worst first.
pub fn spoken(s: &Snapshot) -> String {
    let list: Vec<String> = (0..ROWS as u16)
        .filter_map(|k| {
            let title = text(s, id::ALERT_0 + k).splitn(3, '|').nth(2)?.replace('%', " percent");
            let note = text(s, id::ALERT_NOTE_0 + k);
            Some(if note.is_empty() { format!("{title}.") } else { format!("{title}. {note}.") })
        })
        .collect();
    match list.len() {
        0 => "Nothing needs your attention.".into(),
        1 => list[0].replace(" km.", " kilometers."),
        n => format!("{} things. {}", ["Two", "Three", "Four", "Five"][n.min(5) - 2], list.join(" ")).replace(" km.", " kilometers."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ship() -> Snapshot {
        let mut s = Snapshot::empty();
        for (k, v) in [(id::ACTOR_PRESENT, true), (id::VEH_PRESENT, true), (id::PWR_PLANTS, true), (id::PWR_ENGINES, true), (id::PWR_SHIELD_GEN, true), (id::LANDED, false)] {
            s.put(k, Value::Bool(v));
        }
        s.put(id::HP, Value::F32(1.0));
        s
    }
    fn item(key: &'static str, danger: bool, title: &str) -> Item {
        Item { key, danger, title: title.into(), note: "Note".into() }
    }
    fn at(t: Instant, s: u64) -> Instant {
        t + Duration::from_secs(s)
    }

    #[test]
    fn news_once_then_worse_then_over() {
        let (mut a, t) = (Alerts::default(), Instant::now());
        let hull = [item("hull", false, "Hull 55%")];
        assert_eq!(a.tick(&mut ship(), &hull, None, "21:00", t), None, "gauges settle first");
        assert_eq!(a.tick(&mut ship(), &hull, None, "21:00", at(t, 5)).as_deref(), Some("Hull 55%"));
        assert_eq!(a.tick(&mut ship(), &hull, None, "21:00", at(t, 6)), None, "said once");
        let worse = [item("water", false, "Water 13%"), item("hull", true, "Hull 20%")];
        let mut s = ship();
        assert_eq!(a.tick(&mut s, &worse, None, "21:00", at(t, 7)).as_deref(), Some("Hull 20%"));
        assert_eq!(s.get(id::ALERT_0), &Value::Str("2|10|Hull 20%".into()), "worst first, with its page");
        assert_eq!(s.get(id::ALERT_1), &Value::Str("1|0|Water 13%".into()));
        // Mended: it moves down to what has passed.
        let mut s = ship();
        a.tick(&mut s, &[], None, "21:09", at(t, 11));
        assert_eq!(s.get(id::ALERT_0), &Value::Absent);
        assert_eq!(s.get(id::ALERT_PAST_1), &Value::Str("21:09|Hull repaired".into()));
        assert_eq!(s.get(id::ALERT_PAST_0), &Value::Str("21:09|Had something to drink".into()));
    }

    #[test]
    fn a_lock_that_comes_and_goes_is_one_piece_of_news() {
        let (mut a, t) = (Alerts::default(), Instant::now());
        let lock = [item("missile", true, "Missile lock")];
        assert!(a.tick(&mut ship(), &lock, None, "", t).is_some());
        a.tick(&mut ship(), &[], None, "", at(t, 10));
        assert_eq!(a.tick(&mut ship(), &lock, None, "", at(t, 40)), None);
        a.tick(&mut ship(), &[], None, "", at(t, 50));
        assert!(a.tick(&mut ship(), &lock, None, "", at(t, 200)).is_some());
    }

    #[test]
    fn leaving_the_ship_repairs_nothing() {
        let (mut a, t) = (Alerts::default(), Instant::now());
        a.tick(&mut ship(), &[item("hull", false, "Hull 55%")], None, "", t);
        a.tick(&mut ship(), &[item("hull", false, "Hull 55%")], None, "", at(t, 6));
        let mut s = ship();
        s.put(id::VEH_PRESENT, Value::Bool(false));
        a.tick(&mut s, &[], None, "", at(t, 20));
        assert_eq!(s.get(id::ALERT_PAST_0), &Value::Absent);
        assert_eq!(spoken(&s), "Nothing needs your attention.");
    }

    #[test]
    fn shields_left_off_and_the_contracts_last_minutes() {
        let (mut a, t) = (Alerts::default(), Instant::now());
        let snap = || {
            let mut s = ship();
            s.put(id::PWR_SHIELD_GEN, Value::Bool(false));
            s.put(id::CONTRACT_ENDS_MS, Value::I64(1_000_000));
            s.put(id::GAME_TIME_MS, Value::I64(1_000_000 - 545_000));
            s.put(id::CONTRACT_TITLE, Value::Str("Haul".into()));
            s
        };
        a.tick(&mut snap(), &[], None, "", t);
        let mut s = snap();
        a.tick(&mut s, &[], None, "", at(t, 21));
        assert_eq!(s.get(id::ALERT_0), &Value::Str("1|11|Contract ends in 9 min".into()));
        assert_eq!(s.get(id::ALERT_1), &Value::Str("1|1|Shields are off".into()));
        assert_eq!(spoken(&s), "Two things. Contract ends in 9 min. Haul. Shields are off. The shield generator is switched off.");
    }

    #[test]
    fn quiet_never_hides_a_missile() {
        let t = Instant::now();
        set_quiet(true, t);
        assert!(!may_say("Hydrogen fuel low.", at(t, 10)));
        assert!(may_say("Warning. Incoming missile.", at(t, 10)));
        assert!(may_say("Hydrogen fuel low.", at(t, 301)));
        set_quiet(false, t);
    }
}
