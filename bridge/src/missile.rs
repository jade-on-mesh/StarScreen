//! A missile on you: she says so at once, in few words and never the same ones twice, and asks
//! whether to throw countermeasures. "Yes" (or just "flares!") does it: two or three rounds of a
//! decoy and noise, timed to the missile rather than all at once.
//!
//! What the game tells: its MISL light, and how many decoys and noise are left. Not how far off
//! the missile is, so the timing goes by the light: nothing while it's only a lock (a decoy burns
//! out before the missile comes), the first round once it's on its way and has armed, the next
//! ones 1.3 s apart so there's always a fresh one between you and it, and the third only if it's
//! still coming.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::fields_gen::id;
use crate::snapshot::Snapshot;
use crate::wire::Value;

pub const DECOY: &str = "v_weapon_countermeasure_decoy_launch";
pub const NOISE: &str = "v_weapon_countermeasure_noise_launch";
/// How long their keys are held: long enough for a slow frame to see, short of the quarter second
/// from which the game keeps on launching.
pub const PRESS_MS: u16 = 120;

// ---- What she says ----------------------------------------------------------------------------------

const ALERT: &[&str] = &[
    "Missile lock!", "Missile! Missile!", "We're locked!", "Lock warning!", "Missile inbound!", "They've got a lock!", "Incoming!", "Missile on us!",
    "Someone's locked us up!", "Tone! We're locked!", "Heads up, missile!", "That's a missile lock!", "We've been painted!", "Missile in the air!", "Lock on us!", "Watch it, missile!",
    "Bad news, missile lock!", "They're locking us!", "We're being targeted!", "Missile, coming in!", "Launch warning!", "Eyes up, missile!", "Threat! Missile!", "Seeker's on us!",
    "Uh oh! Missile lock!", "Locked! We're locked!", "Contact with a missile!", "Something's homing on us!", "Alarm! Missile!", "We've got a missile problem!",
];
const OFFER: &[&str] = &[
    "Flares and noise?", "Launch flares and noise?", "Want countermeasures?", "Dump flares?", "Shall I pop flares?", "Countermeasures, say the word!", "Flares, now?", "Do I throw flares and noise?",
    "Decoys and noise?", "Should I dump countermeasures?", "Flares? Quickly!", "Let me pop flares?", "Ready with flares. Go?", "Drop decoys?", "Noise and decoys, go?", "Want me to shake it?",
    "Can I throw everything at it?", "Flares on your word!", "Say go for flares!", "Break it with flares and noise?", "Permission to dump flares?", "Deploy countermeasures?", "Do we flare?", "Throw it off with decoys?",
    "Decoys ready. Launch?", "Flares, noise, both?", "I've got flares. Use them?", "Spoof it?", "Chaff and flares?", "Shall I lose it for you?",
];
/// Nothing to launch.
const BARE: &[&str] = &[
    "Nothing left to throw. Break hard!", "No countermeasures. Turn into it!", "We're out of flares. Evade!", "No flares here. Move!", "I've nothing to launch. Dodge!", "Racks are empty. Break, break!",
    "Can't spoof it from here. Evade!", "No decoys. Get behind something!", "Nothing to launch. Boost and turn!", "Empty. Fly it off!",
];
/// Launching without asking (the automatic countermeasures are on).
const DOING: &[&str] = &[
    "Flares going out!", "Countermeasures, on it!", "Dumping flares and noise!", "Decoys away!", "I'm on it, break hard!", "Popping flares!", "Throwing it off!", "Noise and decoys out!", "Spoofing it!", "Launching decoys!",
];

/// The calls she has made, so none comes twice, and the one ready for next time (its sound is made
/// ahead: a missile doesn't wait for a voice to be fetched).
#[derive(Default, Serialize, Deserialize)]
struct Calls {
    said: HashSet<String>,
    next: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tail {
    Offer,
    Bare,
    Doing,
}

fn file(dir: &Path) -> PathBuf {
    dir.join("missile_calls.json")
}
fn read(dir: &Path) -> Calls {
    std::fs::read(file(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
fn write(dir: &Path, c: &Calls) {
    let _ = std::fs::write(file(dir), serde_json::to_vec(c).unwrap_or_default());
}

fn dice(n: usize) -> usize {
    use std::sync::atomic::{AtomicU64, Ordering};
    static X: AtomicU64 = AtomicU64::new(0);
    let mut x = X.load(Ordering::Relaxed);
    if x == 0 {
        x = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    X.store(x, Ordering::Relaxed);
    (x % n.max(1) as u64) as usize
}

/// A call not made before, sharing neither half with the last one.
fn fresh(c: &Calls, tail: &[&str], not: Option<(usize, usize)>) -> (usize, usize) {
    for _ in 0..4000 {
        let k = (dice(ALERT.len()), dice(tail.len()));
        if not.is_none_or(|n| n.0 != k.0 && n.1 != k.1) && !c.said.contains(&format!("{} {}", ALERT[k.0], tail[k.1])) {
            return k;
        }
    }
    (dice(ALERT.len()), dice(tail.len()))
}

/// The call ready for the next missile: to be made into sound ahead of time.
pub fn ready(dir: &Path) -> String {
    let mut c = read(dir);
    let k = match c.next.filter(|k| k.0 < ALERT.len() && k.1 < OFFER.len()) {
        Some(k) => k,
        None => {
            let k = fresh(&c, OFFER, None);
            c.next = Some(k);
            write(dir, &c);
            k
        }
    };
    format!("{} {}", ALERT[k.0], OFFER[k.1])
}

/// The call to make now. It's never made again.
fn call(dir: &Path, tail: Tail) -> String {
    let mut c = read(dir);
    let line = if tail == Tail::Offer {
        let k = c.next.take().filter(|k| k.0 < ALERT.len() && k.1 < OFFER.len()).unwrap_or_else(|| fresh(&c, OFFER, None));
        let line = format!("{} {}", ALERT[k.0], OFFER[k.1]);
        c.said.insert(line.clone());
        c.next = Some(fresh(&c, OFFER, Some(k)));
        line
    } else {
        let t = if tail == Tail::Bare { BARE } else { DOING };
        let k = fresh(&c, t, None);
        let line = format!("{} {}", ALERT[k.0], t[k.1]);
        c.said.insert(line.clone());
        line
    };
    // Every one used up (nine hundred missiles): from the start.
    if c.said.len() >= ALERT.len() * (OFFER.len() + BARE.len() + DOING.len()) - 40 {
        c.said.clear();
    }
    write(dir, &c);
    LAST.lock().expect("missile call").clone_from(&line);
    line
}

/// Her own call, heard back through the microphone (three words of it or more): not an answer.
pub fn echo(text: &str) -> bool {
    echo_of(&LAST.lock().expect("missile call"), text)
}

fn echo_of(call: &str, text: &str) -> bool {
    let plain = |s: &str| s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    let t = plain(text);
    t.split(' ').count() >= 3 && plain(call).contains(&t)
}
static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Whether an answer to that call means yes, beyond a plain one: "flares!", "go go go", "do it".
pub fn go_words(text: &str) -> bool {
    let t = text.to_lowercase();
    t.split(|c: char| !c.is_alphanumeric()).any(|w| ["go", "flare", "flares", "fire", "dump", "launch", "pop", "drop", "please", "now", "decoy", "decoys", "noise", "chaff", "countermeasures", "send", "hit", "quick", "hurry"].contains(&w))
}

// ---- What she does ------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Say this at once, over anything else; true when it asks for a yes.
    Call(String, bool),
    Press(&'static str, u16),
    Say(String),
}

#[derive(Debug)]
struct Dump {
    asked: Instant,
    rounds: u8,
    next: Option<Instant>,
    noise_at: Option<Instant>,
    had: (i32, i32),
    scm_asked: bool,
    check: Option<Instant>,
}

#[derive(Default)]
pub struct Missiles {
    /// When the light came on, and when it was last seen on.
    lit: Option<Instant>,
    seen: Option<Instant>,
    /// When it first showed a missile on its way (its major states), not only a lock.
    launched: Option<Instant>,
    called: Option<Instant>,
    dump: Option<Dump>,
}

const MAX_ROUNDS: u8 = 3;
const APART: Duration = Duration::from_millis(1300);

fn light(s: &Snapshot) -> u8 {
    match s.get(id::ANN_MISL) {
        Value::U8(v) if matches!(s.get(id::VEH_PRESENT), Value::Bool(true)) => *v,
        _ => 0,
    }
}
fn left(s: &Snapshot) -> (i32, i32) {
    let n = |k| match s.get(k) { Value::I32(v) => (*v).max(0), _ => 0 };
    (n(id::CM_DECOY), n(id::CM_NOISE))
}
fn in_nav(s: &Snapshot) -> bool {
    matches!(s.get(id::MASTER_MODE), Value::U8(1))
}

impl Missiles {
    /// Every tick. `auto`: the automatic countermeasures are on, so it doesn't ask.
    pub fn tick(&mut self, dir: &Path, s: &Snapshot, auto: bool, now: Instant) -> Vec<Do> {
        let mut out = Vec::new();
        let l = light(s);
        let on = matches!(l, 3..=6);
        if on {
            let fresh = self.seen.is_none_or(|t| now.duration_since(t) > Duration::from_secs(3));
            self.seen = Some(now);
            if fresh {
                self.lit = Some(now);
                self.launched = None;
            }
            if matches!(l, 5 | 6) && self.launched.is_none() {
                self.launched = Some(now);
            }
            // One call a missile; while one is being dealt with, or just after, another only if it's new.
            if fresh && self.dump.is_none() && self.called.is_none_or(|t| now.duration_since(t) > Duration::from_secs(6)) {
                self.called = Some(now);
                let (d, n) = left(s);
                if d + n == 0 {
                    out.push(Do::Call(call(dir, Tail::Bare), false));
                } else if auto {
                    out.push(Do::Call(call(dir, Tail::Doing), false));
                    self.go(s, now);
                } else {
                    out.push(Do::Call(call(dir, Tail::Offer), true));
                }
            }
        }
        self.work(s, on, now, &mut out);
        out
    }

    /// The pilot said yes.
    pub fn go(&mut self, s: &Snapshot, now: Instant) {
        if self.dump.is_none() {
            self.dump = Some(Dump { asked: now, rounds: 0, next: None, noise_at: None, had: left(s), scm_asked: false, check: None });
        }
    }

    fn work(&mut self, s: &Snapshot, on: bool, now: Instant, out: &mut Vec<Do>) {
        let Some(d) = &mut self.dump else { return };
        if d.noise_at.is_some_and(|t| now >= t) {
            d.noise_at = None;
            out.push(Do::Press(NOISE, PRESS_MS));
        }
        if let Some(t) = d.check {
            if now >= t {
                let (d0, n0) = d.had;
                let (d1, n1) = left(s);
                let gone = (d0 - d1).max(0) + (n0 - n1).max(0);
                if gone == 0 {
                    out.push(Do::Say(if in_nav(s) { "They didn't launch. We're still in nav mode.".into() } else { "They didn't launch. Fire them yourself!".into() }));
                } else if !on {
                    out.push(Do::Say(format!("Clear. {d1} decoys, {n1} noise left.")));
                }
                self.dump = None;
            }
            return;
        }
        let waited = now.duration_since(d.asked);
        // Nav mode has the countermeasures switched off: combat mode first.
        if d.rounds == 0 && in_nav(s) {
            if !d.scm_asked {
                d.scm_asked = true;
                out.push(Do::Press("v_master_mode_set_scm", 0));
            }
            if waited < Duration::from_secs(5) {
                return;
            }
        }
        if d.next.is_none() {
            // Only a lock so far: hold them until it's launched, but not for long (the light may not
            // tell the two apart), and not at all once the lock is gone.
            let gone = !on && self.seen.is_none_or(|t| now.duration_since(t) > Duration::from_secs(1));
            if gone && self.launched.is_none() && waited > Duration::from_secs(1) {
                out.push(Do::Say("Lock's gone. Holding the flares.".into()));
                self.dump = None;
                return;
            }
            d.next = match self.launched {
                // It arms about a second after launch: anything thrown before that is wasted.
                Some(t) => Some((t + Duration::from_millis(900)).max(now)),
                None if waited >= Duration::from_millis(2500) => Some(now),
                None => None,
            };
        }
        let Some(next) = d.next.filter(|t| now >= *t) else { return };
        // Two rounds whatever happens, the third if it's still coming.
        if d.rounds < 2 || (on && d.rounds < MAX_ROUNDS) {
            d.rounds += 1;
            out.push(Do::Press(DECOY, PRESS_MS));
            d.noise_at = Some(now + Duration::from_millis(300));
            d.next = Some(next.max(now) + APART);
        } else {
            d.check = Some(now + Duration::from_millis(600));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ss-missile-{n}-{}", std::process::id()));
        let _ = std::fs::remove_file(file(&d));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn snap(l: u8, decoy: i32, noise: i32, mode: u8) -> Snapshot {
        let mut s = Snapshot::empty();
        s.put(id::VEH_PRESENT, Value::Bool(true));
        s.put(id::ANN_MISL, Value::U8(l));
        s.put(id::CM_DECOY, Value::I32(decoy));
        s.put(id::CM_NOISE, Value::I32(noise));
        s.put(id::MASTER_MODE, Value::U8(mode));
        s
    }

    #[test]
    fn never_the_same_call_twice() {
        let d = dir("words");
        let mut seen = HashSet::new();
        for _ in 0..300 {
            let next = ready(&d);
            let c = call(&d, Tail::Offer);
            assert_eq!(c, next, "the one made ready is the one said");
            assert!(seen.insert(c.clone()), "{c}");
            assert!(crate::sure::answer(&c).is_none(), "her own words aren't an answer: {c}");
        }
        let (a, b) = (call(&d, Tail::Bare), call(&d, Tail::Doing));
        assert!(seen.insert(a) && seen.insert(b));
    }

    /// Runs it at 20 a second; the light and counts from `at(ms)`. What it did, with when.
    fn run(d: &Path, yes_at: Option<u64>, auto: bool, at: impl Fn(u64, i32, bool) -> Snapshot) -> Vec<(u64, Do)> {
        let (mut m, t0, mut out, mut decoys, mut scm) = (Missiles::default(), Instant::now(), Vec::new(), 24, false);
        for ms in (0..15_000u64).step_by(50) {
            let now = t0 + Duration::from_millis(ms);
            let s = at(ms, decoys, scm);
            if yes_at == Some(ms) {
                m.go(&s, now);
            }
            for x in m.tick(d, &s, auto, now) {
                match &x {
                    Do::Press(DECOY, _) => decoys -= 1,
                    Do::Press("v_master_mode_set_scm", _) => scm = true,
                    _ => {}
                }
                out.push((ms, x));
            }
        }
        out
    }
    fn presses(v: &[(u64, Do)], a: &str) -> Vec<u64> {
        v.iter().filter(|(_, x)| matches!(x, Do::Press(b, _) if *b == a)).map(|(t, _)| *t).collect()
    }

    #[test]
    fn asks_and_launches_in_rounds() {
        let d = dir("rounds");
        // Locked at 1 s, launched at 4 s, gone at 9 s; yes at 2.5 s.
        let light = |ms: u64| match ms { 1000..4000 => 4, 4000..9000 => 5, _ => 1 };
        let v = run(&d, Some(2500), false, |ms, n, _| snap(light(ms), n, 10, 2));
        assert!(matches!(&v[0], (1000, Do::Call(_, true))), "{v:?}");
        // Held while it's only a lock, then the first once it has armed, three in all.
        assert_eq!(presses(&v, DECOY), [4900, 6200, 7500]);
        assert_eq!(presses(&v, NOISE), [5200, 6500, 7800]);
        assert!(matches!(&v.last().unwrap().1, Do::Say(t) if t.starts_with("Clear. 21 decoys")) || v.iter().filter(|x| matches!(x.1, Do::Say(_))).count() == 0, "{v:?}");
        // No answer: nothing is launched, and it isn't said again for the same missile.
        let v = run(&d, None, false, |ms, n, _| snap(light(ms), n, 10, 2));
        assert_eq!(v.len(), 1);
        // The lock breaks before it's launched: they're kept.
        let v = run(&d, Some(1500), false, |ms, n, _| snap(if (1000..2000).contains(&ms) { 4 } else { 1 }, n, 10, 2));
        assert!(presses(&v, DECOY).is_empty() && matches!(&v.last().unwrap().1, Do::Say(t) if t.contains("Holding")), "{v:?}");
        // A light that never says "launched": after two and a half seconds they go anyway.
        let v = run(&d, Some(1500), false, |ms, n, _| snap(if (1000..5000).contains(&ms) { 3 } else { 1 }, n, 10, 2));
        assert_eq!(presses(&v, DECOY), [4000, 5300]);
    }

    #[test]
    fn nav_mode_empty_racks_and_automatic() {
        let d = dir("modes");
        // Nav mode has them switched off: combat mode first.
        let v = run(&d, Some(1500), false, |ms, n, scm| snap(if (1000..9000).contains(&ms) { 5 } else { 1 }, n, 10, if scm && ms > 3500 { 2 } else { 1 }));
        assert_eq!(presses(&v, "v_master_mode_set_scm"), [1500]);
        assert_eq!(presses(&v, DECOY)[0], 3550);
        // Nothing left: a warning, no question.
        let v = run(&d, None, false, |ms, _, _| snap(if ms > 1000 { 5 } else { 1 }, 0, 0, 2));
        assert!(matches!(&v[..], [(_, Do::Call(_, false))]), "{v:?}");
        // On its own, when that's switched on.
        let v = run(&d, None, true, |ms, n, _| snap(if (1000..9000).contains(&ms) { 5 } else { 1 }, n, 10, 2));
        assert!(matches!(&v[0].1, Do::Call(_, false)) && presses(&v, DECOY).len() == 3, "{v:?}");
        // The keys got nowhere: she says so.
        let v = run(&d, Some(1100), false, |ms, _, _| snap(if (1000..3000).contains(&ms) { 5 } else { 1 }, 24, 10, 2));
        assert!(matches!(&v.last().unwrap().1, Do::Say(t) if t.starts_with("They didn't launch")), "{v:?}");
    }

    #[test]
    fn what_counts_as_go() {
        for y in ["Flares!", "go go go", "do it now", "launch them", "Yes please"] {
            assert!(go_words(y) || crate::sure::answer(y) == Some(true), "{y}");
        }
        assert!(!go_words("what's my fuel"));
        let echo = |t| echo_of("We're locked! Flares and noise?", t);
        assert!(echo("flares and noise") && !echo("flares") && !echo("yes flares and noise"));
    }
}
