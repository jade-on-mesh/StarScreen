//! Where you left each ship.
//!
//! The game's log says how many vehicles are stored at a location but never which, and telemetry
//! only knows the one you're in. So StarScreen notes where each was the last time you were in its
//! seat: the place the game names, or on open ground your position from /showlocation. Ships flown
//! before this existed are filled in from your recorded flights. Kept on this PC (`parked.json`),
//! LIVE and PTU apart.
//!
//! What it can't know: a ship called to another hangar at a terminal shows where you left it until
//! you're in it again, and two ships of the same model count as one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};

use crate::fields_gen::id;
use crate::gamelog::LogEvent;
use crate::navcore as nc;
use crate::navigator::Target;
use crate::snapshot::Snapshot;
use crate::starmap::{Data, Poi, DATA};
use crate::wire::Value;

/// A /showlocation position this fresh is where the ship stands.
const FRESH_S: i64 = 120;
/// Getting out and pressing Locate within this long places the ship too.
const AFTER_MS: i64 = 5 * 60_000;
/// Taking a ship this soon after leaving a small vehicle at the same place: it may be aboard.
const LOADED_MS: i64 = 15 * 60_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ship {
    /// Its number, for Navigation ("poi:-3").
    pub n: i64,
    pub name: String,
    pub class: String,
    /// 1 ship, 2 ground, 3 gravlev.
    pub kind: u8,
    pub system: String,
    pub body: String,
    pub place: String,
    /// Where its last quantum travel went, when the game named nothing else since.
    pub after: String,
    pub landed: bool,
    /// Latitude, longitude, metres above the datum on `body`.
    pub pos: Option<[f64; 3]>,
    /// The position is worked out from an older fix, speed and heading.
    pub rough: bool,
    /// When you were last in it.
    pub ms: i64,
    pub aboard: bool,
    /// When it was destroyed.
    pub lost: i64,
    /// The ship it may have been driven into.
    pub inside: i64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Book {
    next: i64,
    /// Your recorded flights have been read.
    read: bool,
    channels: BTreeMap<String, Vec<Ship>>,
}

/// Where you are, from Navigation.
#[derive(Clone, Debug, Default)]
pub struct Fix {
    pub body: String,
    pub pos: [f64; 3],
    /// Seconds since the position it comes from.
    pub age_s: i64,
    /// You've moved since: carried on by speed and heading.
    pub moved: bool,
}

#[derive(Default)]
struct State {
    dir: PathBuf,
    channel: String,
    book: Book,
    /// The ship you're in.
    cur: Option<i64>,
    gone_ms: i64,
    going: String,
    after: String,
    qt: u8,
    saved_ms: i64,
    dirty: bool,
    /// What Navigation has is out of date.
    stale: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(dir: &Path, f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().expect("parked");
    if g.as_ref().is_none_or(|s| s.dir != dir) {
        let mut book: Book = std::fs::read(dir.join("parked.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        book.channels.values_mut().flatten().for_each(|s| s.aboard = false);
        *g = Some(State { dir: dir.to_path_buf(), channel: "LIVE".into(), book, stale: true, ..Default::default() });
    }
    let s = g.as_mut().expect("parked");
    let r = f(s);
    if std::mem::take(&mut s.dirty) {
        let tmp = s.dir.join("parked.json.new");
        if let Err(e) = serde_json::to_vec(&s.book).map_err(std::io::Error::from).and_then(|j| std::fs::write(&tmp, j)).and_then(|()| std::fs::rename(&tmp, s.dir.join("parked.json"))) {
            tracing::warn!("parked.json: {e}");
        }
    }
    r
}

fn st(s: &Snapshot, f: u16) -> String {
    match s.get(f) {
        Value::Str(v) => v.trim().to_owned(),
        _ => String::new(),
    }
}
fn by(s: &Snapshot, f: u16) -> u8 {
    match s.get(f) {
        Value::U8(v) => *v,
        _ => 0,
    }
}
fn yes(s: &Snapshot, f: u16) -> bool {
    matches!(s.get(f), Value::Bool(true))
}

impl State {
    fn ships(&mut self) -> &mut Vec<Ship> {
        self.book.channels.entry(self.channel.clone()).or_default()
    }

    /// The ship channel you're in ("RSI Ursa Medivac : Ann") says whose it is; without one, the
    /// pilot's seat does.
    fn mine(&mut self, name: &str, role: u8, channel: &str, me: &str) -> bool {
        if let Some((ship, owner)) = channel.split_once(" : ") {
            let owner = owner.split('|').next().unwrap_or("").trim();
            if !me.is_empty() && !owner.is_empty() && name.to_lowercase().contains(&ship.trim().to_lowercase()) {
                return owner.eq_ignore_ascii_case(me);
            }
        }
        role < 2 || self.ships().iter().any(|s| s.name == name)
    }

    /// One look at the game. True when you've just taken or left a ship.
    fn see(&mut self, snap: &Snapshot, me: &str, fix: Option<&Fix>, ms: i64) -> bool {
        // Where the last quantum travel went: the only name there is for some places.
        let qt = by(snap, id::QT_STATE);
        if qt == 4 {
            let d = st(snap, id::QT_DEST);
            if self.qt != 4 {
                self.going.clear();
                self.after.clear();
            }
            if !d.is_empty() {
                self.going = d;
            }
        } else if self.qt == 4 {
            self.after = std::mem::take(&mut self.going);
        }
        self.qt = qt;
        let (name, system) = (st(snap, id::VEH_NAME), st(snap, id::LOC_SYSTEM));
        let inside = yes(snap, id::VEH_PRESENT) && !name.is_empty();
        if !inside {
            let Some(n) = self.cur else { return self.locate_after(snap, fix, ms) };
            if self.gone_ms == 0 {
                self.gone_ms = ms;
            }
            if ms - self.gone_ms < 3000 {
                return false;
            }
            self.cur = None;
            self.gone_ms = 0;
            if let Some(s) = self.ships().iter_mut().find(|s| s.n == n) {
                s.aboard = false;
            }
            self.dirty = true;
            self.stale = true;
            return true;
        }
        self.gone_ms = 0;
        if system.is_empty() || !self.mine(&name, by(snap, id::CREW_ROLE), &st(snap, id::CREW_ABOARD), me) {
            return false;
        }
        let (body, place, after) = (st(snap, id::LOC_BODY), st(snap, id::LOC_PLACE), self.after.clone());
        let kind = by(snap, id::VEH_TYPE);
        let known = self.ships().iter().position(|s| s.name == name);
        let i = known.unwrap_or_else(|| {
            self.book.next += 1;
            let n = self.book.next;
            self.ships().push(Ship { n, name: name.clone(), ..Default::default() });
            self.ships().len() - 1
        });
        let n = self.ships()[i].n;
        let took = self.cur != Some(n);
        if took {
            if let Some(o) = self.cur {
                if let Some(s) = self.ships().iter_mut().find(|s| s.n == o) {
                    s.aboard = false;
                }
            }
            // A small vehicle left here a moment ago may have been driven aboard.
            if kind == 1 {
                for s in self.ships().iter_mut().filter(|s| s.n != n && s.kind > 1 && s.lost == 0 && ms - s.ms < LOADED_MS && s.system == system && s.body == body) {
                    s.inside = n;
                }
            }
        }
        self.cur = Some(n);
        // Between places there's no telling: it stays where it was last seen.
        let travelling = qt == 4;
        let was_dirty = self.dirty;
        let s = &mut self.ships()[i];
        s.class = st(snap, id::VEH_CLASS);
        s.kind = kind;
        s.aboard = true;
        s.lost = 0;
        s.inside = 0;
        s.ms = ms;
        if !travelling {
            s.landed = yes(snap, id::LANDED);
            s.after = if place.is_empty() && body.is_empty() { after } else { String::new() };
            (s.system, s.body, s.place) = (system, body, place);
            let at = fix.filter(|f| !f.body.is_empty() && (s.body.is_empty() || f.body.eq_ignore_ascii_case(&s.body)) && (!f.moved || f.age_s < 900));
            s.pos = at.map(|f| f.pos);
            s.rough = at.is_some_and(|f| f.moved && f.age_s > FRESH_S);
        }
        self.dirty = was_dirty || took || ms - self.saved_ms > 60_000;
        if self.dirty {
            self.saved_ms = ms;
        }
        self.stale |= took;
        took
    }

    /// On foot by a ship left without a position: pressing Locate now places it.
    fn locate_after(&mut self, snap: &Snapshot, fix: Option<&Fix>, ms: i64) -> bool {
        let Some(f) = fix.filter(|f| !f.body.is_empty() && !f.moved) else { return false };
        if by(snap, id::LOCOMOTION) != 1 {
            return false;
        }
        let fixed = ms - f.age_s * 1000;
        let Some(s) = self.ships().iter_mut().max_by_key(|s| s.ms) else { return false };
        if (s.pos.is_some() && !s.rough) || !s.place.is_empty() || !s.landed || s.lost > 0 || ms - s.ms > AFTER_MS || fixed < s.ms || !f.body.eq_ignore_ascii_case(&s.body) {
            return false;
        }
        s.pos = Some(f.pos);
        s.rough = false;
        self.dirty = true;
        self.stale = true;
        true
    }
}

/// Every look at the game: `fix` is Navigation's position.
pub fn tick(dir: &Path, snap: &Snapshot, me: &str, fix: Option<&Fix>, ms: i64) {
    let boarded = with(dir, |s| s.see(snap, me, fix, ms).then_some(s.cur).flatten());
    // In the ship you were looking for: found.
    if let Some(n) = boarded {
        let key = Target::Poi(-n).key();
        if crate::navigator::VIEW.lock().expect("nav view").dest_key == key {
            crate::navigator::APP_CMDS.lock().expect("nav cmds").push(crate::navigator::Cmd::Clear);
        }
    }
    show(dir);
}

pub fn set_channel(dir: &Path, channel: &str) {
    if channel.is_empty() {
        return;
    }
    with(dir, |s| {
        if s.channel != channel {
            s.channel = channel.to_owned();
            s.cur = None;
            s.stale = true;
        }
    });
}

/// One of your ships destroyed.
pub fn hear(dir: &Path, e: &LogEvent, me: &str, geid: u64, now: i64) {
    let lost = match e {
        LogEvent::VehicleDestroyed { vehicle, driver, level, owner, .. } if *level >= 2 && ((geid != 0 && *owner == geid) || (!me.is_empty() && driver.eq_ignore_ascii_case(me))) => vehicle,
        _ => return,
    };
    let at = crate::gamelog::utc_of(e).unwrap_or(now);
    with(dir, |s| {
        let cur = s.cur;
        if let Some(x) = s.ships().iter_mut().find(|x| !x.class.is_empty() && is_class(lost, &x.class)) {
            x.lost = at;
            x.aboard = false;
            if cur == Some(x.n) {
                s.cur = None;
            }
            s.dirty = true;
            s.stale = true;
        }
    });
}

/// "RSI_Zeus_CL_8912345" is an RSI_Zeus_CL, "RSI_Zeus_CLX_1" isn't.
fn is_class(vehicle: &str, class: &str) -> bool {
    vehicle.len() >= class.len() && vehicle.is_char_boundary(class.len()) && vehicle[..class.len()].eq_ignore_ascii_case(class) && vehicle[class.len()..].chars().all(|c| c == '_' || c.is_ascii_digit())
}

/// Ships flown before this was kept: from the recorded flights, once, in the background.
pub fn read_flights(dir: PathBuf, flights: PathBuf) {
    if with(&dir, |s| s.book.read) {
        return;
    }
    std::thread::spawn(move || {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&flights).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "vmfr")).collect();
        files.sort();
        let mut old = State { channel: "LIVE".into(), ..Default::default() };
        for f in &files {
            // One flight is one ship: the next starts with nobody in a seat.
            old.cur = None;
            (old.qt, old.gone_ms) = (0, 0);
            old.after.clear();
            crate::recorder::each_frame(f, |snap, ms| {
                old.see(snap, "", None, ms);
            });
        }
        let found = std::mem::take(old.ships());
        let n = with(&dir, |s| {
            let mut n = 0;
            let map: BTreeMap<i64, i64> = found.iter().map(|f| {
                let to = match s.ships().iter().find(|x| x.name == f.name) {
                    Some(x) => x.n,
                    None => {
                        s.book.next += 1;
                        s.book.next
                    }
                };
                (f.n, to)
            }).collect();
            for mut f in found {
                if s.ships().iter().any(|x| x.name == f.name) {
                    continue;
                }
                f.n = map[&f.n];
                f.inside = map.get(&f.inside).copied().unwrap_or(0);
                f.aboard = false;
                s.ships().push(f);
                n += 1;
            }
            s.book.read = true;
            s.dirty = true;
            s.stale = true;
            n
        });
        tracing::info!("where your ships are: {n} from {} recorded flights", files.len());
    });
}

/// LIVE or PTU, for what's kept apart by it.
pub fn channel() -> String {
    STATE.lock().expect("parked").as_ref().map_or_else(|| "LIVE".into(), |s| s.channel.clone())
}

pub fn forget(dir: &Path, n: i64) -> bool {
    with(dir, |s| {
        let before = s.ships().len();
        s.ships().retain(|x| x.n != n || x.aboard);
        s.dirty = s.ships().len() != before;
        s.stale |= s.dirty;
        s.dirty
    })
}

/// The ship as a place Navigation can lead to. None: nothing to lead to.
fn poi(s: &Ship, d: &Data) -> Option<Poi> {
    let called = |p: Poi, at: String| Poi { id: -s.n, name: s.name.clone(), kind: at, subtype: String::new(), qt_marker: -1, quantum_target: false, ..p };
    let some = |x: &str| (!x.is_empty()).then_some(x.to_owned());
    for (name, body) in [(&s.place, some(&s.body)), (&s.body, None), (&s.after, None)] {
        if name.is_empty() || d.container(name).is_some_and(|c| c.body.is_surface()) {
            continue;
        }
        if let Some(p) = crate::navigator::match_place(d, name, body.as_deref(), Some(s.system.as_str())) {
            return Some(called(p.clone(), format!("Your ship, at {}", p.name)));
        }
    }
    let c = d.container(&s.body)?;
    let [lat, lon, h] = s.pos?;
    let km = nc::local_km(lat, lon, (c.body.radius_m + h) / 1000.0);
    Some(called(Poi { system: c.body.system.clone(), planet: c.body.name.clone(), lat, lon, height_m: h, local_km: km, ..Default::default() }, if s.rough { "Your ship, about here".into() } else { "Your ship".into() }))
}

/// Gives Navigation the ships it can lead to, when they've changed or StarMap has just loaded.
fn show(dir: &Path) {
    let Some(list) = with(dir, |s| {
        let due = std::mem::take(&mut s.stale);
        (due || crate::starmap::SHIPS_DUE.swap(false, std::sync::atomic::Ordering::Relaxed)).then(|| s.ships().clone())
    }) else { return };
    let mut d = DATA.lock().expect("starmap");
    let v: Vec<Poi> = list.iter().filter(|s| s.lost == 0).filter_map(|s| poi(s, &d)).collect();
    d.ships = v;
}

/// What Navigation should lead to for a ship: the ship, or the planet or moon it's somewhere on.
pub fn target(n: i64, d: &Data) -> Option<Target> {
    if d.poi(-n).is_some() {
        return Some(Target::Poi(-n));
    }
    let g = STATE.lock().expect("parked");
    let s = g.as_ref()?;
    let x = s.book.channels.get(&s.channel)?.iter().find(|x| x.n == n && x.lost == 0)?;
    let on = [&x.body, &x.after].into_iter().find_map(|b| d.container(b)).map(|c| Target::Body(c.id));
    on
}

/// For the panels' list, the newest first: number, name, where in few words.
pub fn rows() -> Vec<(i64, String, String)> {
    let g = STATE.lock().expect("parked");
    let Some(s) = g.as_ref() else { return Vec::new() };
    let mut v: Vec<&Ship> = s.book.channels.get(&s.channel).into_iter().flatten().filter(|x| !x.aboard).collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.ms));
    v.into_iter().map(|x| (x.n, x.name.clone(), if x.lost > 0 { "destroyed".into() } else { spot(x) })).collect()
}

/// "Area18", "Nyx I", "Nyx, in space".
fn spot(s: &Ship) -> String {
    for x in [&s.place, &s.body, &s.after] {
        if !x.is_empty() {
            return x.clone();
        }
    }
    format!("{}, in space", s.system)
}

/// "at Area18 on ArcCorp, in Stanton".
fn whereabouts(s: &Ship, d: &Data) -> String {
    let surface = |b: &str| d.container(b).is_some_and(|c| c.body.is_surface());
    let sys = if s.system.is_empty() { String::new() } else { format!(", in {}", s.system) };
    if !s.place.is_empty() {
        let on = if s.body.is_empty() || s.body == s.place || !surface(&s.body) { String::new() } else { format!(" on {}", s.body) };
        return format!("{} {}{on}{sys}", if s.landed { "at" } else { "by" }, s.place);
    }
    let (b, named) = if s.body.is_empty() { (&s.after, false) } else { (&s.body, true) };
    if b.is_empty() {
        return format!("in open space{sys}");
    }
    let word = match (named && (surface(b) || !(d.is_not_a_body(b) || b.ends_with("Gateway") || b.contains("Station"))), s.landed) {
        (true, true) => "on",
        (false, true) => "at",
        (_, false) => "near",
    };
    format!("{word} {b}{sys}")
}

fn ago(ms: i64) -> String {
    let m = ms.max(0) / 60_000;
    match m {
        0..=1 => "just now".into(),
        2..=89 => format!("{m} minutes ago"),
        90..=2159 => format!("{} hours ago", (m + 30) / 60),
        _ => format!("{} days ago", (m + 720) / 1440),
    }
}

/// "RSI Zeus Mk II CL" said out loud: without the maker.
fn short(name: &str) -> &str {
    name.split_once(' ').map_or(name, |(_, r)| r)
}

fn list(dir: &Path) -> Vec<Ship> {
    let mut v = with(dir, |s| s.ships().clone());
    v.sort_by_key(|x| (std::cmp::Reverse(x.aboard), std::cmp::Reverse(x.ms)));
    v
}

/// For the app.
pub fn report(dir: &Path) -> J {
    let v = list(dir);
    let d = DATA.lock().expect("starmap");
    let view = crate::navigator::VIEW.lock().expect("nav view").clone();
    let all: Vec<J> = v
        .iter()
        .map(|s| {
            let exact = d.poi(-s.n);
            let away = exact.filter(|p| p.system.eq_ignore_ascii_case(&view.system)).and_then(|p| Some(nc::dist(view.pos?, nc::to_system_m(&d.container(&p.planet)?.body, p.local_km, view.at))));
            json!({"n": s.n, "name": s.name, "where": whereabouts(s, &d), "ms": s.ms, "aboard": s.aboard, "lost": s.lost, "rough": s.rough && s.place.is_empty(),
                "exact": exact.is_some(), "guide": !s.aboard && s.lost == 0 && (exact.is_some() || [&s.body, &s.after].into_iter().any(|b| d.container(b).is_some())),
                "dist": away.map(nc::fmt_dist), "inside": v.iter().find(|x| x.n == s.inside).map(|x| x.name.clone()), "dest": view.dest_key == Target::Poi(-s.n).key()})
        })
        .collect();
    json!({"ships": all})
}

/// What was asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    /// Where all of them are.
    All,
    /// Where one is, by its words ("" for the last one left).
    Where(&'static str),
    /// Lead me there.
    Go(&'static str),
}

/// "Where did I park my Zeus", "take me back to my ship", "where are my ships". A name only counts
/// when it's one of your ships: "where's my helmet" isn't for here.
pub fn ask(t: &str) -> Option<Ask> {
    if ["where are my ships", "where are all my ships", "where are my ships parked", "where did i leave my ships", "where did i park my ships", "where have i left my ships", "list my ships"].contains(&t) {
        return Some(Ask::All);
    }
    if ["where did i park", "where am i parked", "where have i parked", "where are we parked"].contains(&t) {
        return Some(Ask::Where(""));
    }
    let lead = |l: &[&str]| l.iter().find_map(|p| t.strip_prefix(p)).map(str::trim);
    let asks = lead(&["where did i park ", "where did i leave ", "where have i parked ", "where have i left ", "where is ", "where's ", "where did we park ", "where did we leave "]);
    let goes = lead(&["take me back to ", "take me to ", "guide me back to ", "guide me to ", "lead me back to ", "lead me to ", "set a course for ", "set course for ", "set a course to ", "navigate to ", "get me back to ", "find "]);
    let (what, go) = asks.map(|x| (x, false)).or(goes.map(|x| (x, true)))?;
    let what = what.trim_end_matches(" parked").trim_end_matches(" again").trim();
    let (own, what) = match ["my ", "the ", "our "].iter().find_map(|p| what.strip_prefix(p)) {
        Some(r) => (true, r),
        None => (false, what),
    };
    let words = if own && matches!(what, "ship" | "last ship" | "vehicle") {
        ""
    } else {
        let g = STATE.lock().expect("parked");
        let known = own && g.as_ref().and_then(|s| s.book.channels.get(&s.channel)).is_some_and(|v| !find(v, what).is_empty());
        if !known {
            return None;
        }
        Box::leak(what.to_owned().into_boxed_str())
    };
    Some(if go { Ask::Go(words) } else { Ask::Where(words) })
}

/// The ships all those words are in the name of, the newest first.
fn find<'a>(v: &'a [Ship], what: &str) -> Vec<&'a Ship> {
    let norm = |s: &str| s.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>();
    let words: Vec<String> = norm(what).split_whitespace().filter(|w| !matches!(*w, "ship" | "the" | "s")).map(|w| match w { "2" | "two" => "ii".into(), "mark" => "mk".into(), w => w.to_owned() }).collect();
    let mut hits: Vec<&Ship> = v
        .iter()
        .filter(|s| {
            let n = norm(&s.name);
            !words.is_empty() && words.iter().all(|w| if w.len() < 3 { n.split_whitespace().any(|x| x == w) } else { n.contains(w.as_str()) })
        })
        .collect();
    hits.sort_by_key(|x| std::cmp::Reverse(x.ms));
    hits
}

/// The answer, spoken; for "take me there", Navigation is set too.
pub fn answer(dir: &Path, a: Ask, now: i64) -> String {
    let v = list(dir);
    if v.is_empty() {
        return "I haven't seen you in a ship of yours yet. I note where each one is when you get out.".into();
    }
    let d = DATA.lock().expect("starmap");
    let of = |n: i64| v.iter().find(|x| x.n == n && n != 0);
    let one = |s: &Ship| -> String {
        let name = short(&s.name);
        if s.aboard {
            return format!("You're in your {name}.");
        }
        if s.lost > 0 {
            return format!("Your {name} was destroyed {}. You'll have to claim it.", ago(now - s.lost));
        }
        let mut t = format!("You left your {name} {}, {}.", whereabouts(s, &d), ago(now - s.ms));
        // Driven into a ship that has moved on since.
        if let Some(c) = of(s.inside).filter(|c| c.lost == 0 && c.ms > s.ms && (c.aboard || spot(c) != spot(s))) {
            t += &format!(" If you drove it into your {}, it went along{}.", short(&c.name), if c.aboard { " and it's with you now".to_owned() } else { format!(" and is now {}", whereabouts(c, &d)) });
        }
        t
    };
    let last = || v.iter().find(|s| !s.aboard && s.kind <= 1).or(v.first());
    match a {
        Ask::All => {
            let away: Vec<&Ship> = v.iter().filter(|s| !s.aboard).collect();
            let mut t: Vec<String> = away.iter().take(4).map(|s| if s.lost > 0 { format!("The {} was destroyed", short(&s.name)) } else { format!("{} {}", short(&s.name), whereabouts(s, &d)) }).collect();
            if t.is_empty() {
                return one(&v[0]);
            }
            if away.len() > 4 {
                t.push(format!("And {} more: they're all in the app's Logbook", away.len() - 4));
            }
            t.join(". ") + "."
        }
        Ask::Where(w) => {
            let hits = if w.is_empty() { last().into_iter().collect() } else { find(&v, w) };
            hits.iter().take(3).map(|s| one(s)).collect::<Vec<_>>().join(" ")
        }
        Ask::Go(w) => {
            let Some(s) = (if w.is_empty() { last() } else { find(&v, w).first().copied() }) else { return "I don't know that ship.".into() };
            if s.aboard || s.lost > 0 {
                return one(s);
            }
            match target(s.n, &d) {
                Some(t @ Target::Poi(_)) => {
                    crate::navigator::APP_CMDS.lock().expect("nav cmds").push(crate::navigator::Cmd::Set(t));
                    format!("Navigation is set to your {}, {}.", short(&s.name), whereabouts(s, &d))
                }
                Some(t) => {
                    crate::navigator::APP_CMDS.lock().expect("nav cmds").push(crate::navigator::Cmd::Set(t));
                    format!("All I know is that your {} is {}, so that's where Navigation is set. Next time, press Locate as you get out and I'll have the spot.", short(&s.name), whereabouts(s, &d))
                }
                None => format!("You left your {} {}. I have no position for that, so I can't lead you there.", short(&s.name), whereabouts(s, &d)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;

    fn seat(name: &str, class: &str, kind: u8, sys: &str, body: &str, place: &str, landed: bool) -> Snapshot {
        let mut s = Snapshot::empty();
        let t = |v: &str| if v.is_empty() { Value::Absent } else { Value::Str(v.into()) };
        s.put(id::VEH_PRESENT, Value::Bool(true));
        s.put(id::VEH_NAME, t(name));
        s.put(id::VEH_CLASS, t(class));
        s.put(id::VEH_TYPE, Value::U8(kind));
        s.put(id::CREW_ROLE, Value::U8(1));
        s.put(id::LOC_SYSTEM, t(sys));
        s.put(id::LOC_BODY, t(body));
        s.put(id::LOC_PLACE, t(place));
        s.put(id::LANDED, Value::Bool(landed));
        s.put(id::QT_STATE, Value::U8(2));
        s
    }
    fn foot() -> Snapshot {
        let mut s = Snapshot::empty();
        s.put(id::LOCOMOTION, Value::U8(1));
        s.put(id::VEH_PRESENT, Value::Bool(false));
        s
    }
    fn state() -> State {
        State { channel: "LIVE".into(), ..Default::default() }
    }
    fn map() -> Data {
        let mut d = Data::default();
        d.containers = crate::starmap::parse_containers(&json!([
            {"item_id": 1, "System": "Stanton", "ObjectContainer": "ArcCorp", "Type": "Planet", "BodyRadius": 800000.0, "XCoord": 1.0e10, "YCoord": 0, "ZCoord": 0},
            {"item_id": 2, "System": "Nyx", "ObjectContainer": "Nyx I", "Type": "Planet", "BodyRadius": 900000.0, "XCoord": 2.0e10, "YCoord": 0, "ZCoord": 0}
        ]));
        d.pois.push(Poi { id: 9, system: "Stanton".into(), planet: "ArcCorp".into(), name: "Area18".into(), kind: "Landing Zone".into(), lat: 10.0, lon: 20.0, ..Default::default() });
        d.index();
        d
    }

    #[test]
    fn a_ship_is_where_you_left_it() {
        let mut s = state();
        let zeus = seat("RSI Zeus Mk II CL", "RSI_Zeus_CL", 1, "Stanton", "ArcCorp", "Area18", true);
        assert!(s.see(&zeus, "Jade", None, MIN), "took it");
        assert!(!s.see(&zeus, "Jade", None, 2 * MIN));
        assert!(!s.see(&foot(), "Jade", None, 3 * MIN), "a moment's gap isn't leaving it");
        assert!(s.see(&foot(), "Jade", None, 3 * MIN + 4000));
        let x = s.ships()[0].clone();
        assert_eq!((x.place.as_str(), x.ms, x.aboard, x.landed), ("Area18", 2 * MIN, false, true));
        let d = map();
        assert_eq!(whereabouts(&x, &d), "at Area18 on ArcCorp, in Stanton");
        let p = poi(&x, &d).unwrap();
        assert_eq!((p.id, p.lat, p.name.as_str(), p.kind.as_str()), (-1, 10.0, "RSI Zeus Mk II CL", "Your ship, at Area18"));
        // Someone else's ship, by its channel or from its back seat, isn't yours to find.
        let mut his = seat("RSI Ursa Medivac", "RSI_Ursa_Medivac", 2, "Stanton", "ArcCorp", "", true);
        his.put(id::CREW_ABOARD, Value::Str("RSI Ursa Medivac : Ann|Bob".into()));
        assert!(!s.see(&his, "Jade", None, 9 * MIN));
        his.put(id::CREW_ABOARD, Value::Absent);
        his.put(id::CREW_ROLE, Value::U8(3));
        assert!(!s.see(&his, "Jade", None, 9 * MIN));
        assert_eq!(s.ships().len(), 1);
    }

    #[test]
    fn on_open_ground_the_position_counts() {
        let mut s = state();
        let d = map();
        let zeus = seat("RSI Zeus Mk II CL", "RSI_Zeus_CL", 1, "Nyx", "Nyx I", "", true);
        s.see(&zeus, "Jade", None, MIN);
        s.see(&foot(), "Jade", None, 2 * MIN);
        s.see(&foot(), "Jade", None, 2 * MIN + 4000);
        assert_eq!(whereabouts(&s.ships()[0].clone(), &d), "on Nyx I, in Nyx");
        assert!(poi(&s.ships()[0].clone(), &d).is_none(), "somewhere on a planet is nowhere to lead to");
        // Locate pressed after getting out: that's the ship's place. An older one isn't.
        let fix = |age_s| Fix { body: "Nyx I".into(), pos: [1.5, 2.5, 300.0], age_s, moved: false };
        assert!(!s.see(&foot(), "Jade", Some(&fix(200)), 3 * MIN));
        assert!(s.see(&foot(), "Jade", Some(&fix(1)), 3 * MIN));
        let p = poi(&s.ships()[0].clone(), &d).unwrap();
        assert_eq!((p.lat, p.lon, p.planet.as_str(), p.kind.as_str()), (1.5, 2.5, "Nyx I", "Your ship"));
        // ...and walking on doesn't move it.
        assert!(!s.see(&foot(), "Jade", Some(&Fix { pos: [9.0, 9.0, 0.0], ..fix(0) }), 4 * MIN));
    }

    #[test]
    fn the_last_jump_names_a_place_the_game_doesnt() {
        let mut s = state();
        let mut z = seat("RSI Zeus Mk II CL", "RSI_Zeus_CL", 1, "Nyx", "", "", false);
        z.put(id::QT_STATE, Value::U8(4));
        z.put(id::QT_DEST, Value::Str("People's Service Station Delta".into()));
        s.see(&z, "", None, MIN);
        z.put(id::QT_STATE, Value::U8(2));
        z.put(id::QT_DEST, Value::Absent);
        z.put(id::LANDED, Value::Bool(true));
        s.see(&z, "", None, 2 * MIN);
        assert_eq!(whereabouts(&s.ships()[0].clone(), &map()), "at People's Service Station Delta, in Nyx");
    }

    #[test]
    fn a_bike_may_have_gone_along_in_the_ship() {
        let mut s = state();
        s.see(&seat("Drake Dragonfly Yellowjacket", "DRAK_Dragonfly_Yellow", 3, "Nyx", "Nyx I", "", true), "", None, MIN);
        s.see(&foot(), "", None, 2 * MIN);
        s.see(&foot(), "", None, 2 * MIN + 4000);
        s.see(&seat("RSI Zeus Mk II CL", "RSI_Zeus_CL", 1, "Nyx", "Nyx I", "", true), "", None, 5 * MIN);
        assert_eq!(s.ships()[0].inside, 2);
        assert!(is_class("RSI_Zeus_CL_8912345", "RSI_Zeus_CL") && !is_class("RSI_Zeus_CLX_1", "RSI_Zeus_CL"));
    }

    #[test]
    fn asked_answered_forgotten_and_lost() {
        let dir = std::env::temp_dir().join(format!("ss-parked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        tick(&dir, &seat("RSI Zeus Mk II CL", "RSI_Zeus_CL", 1, "Stanton", "ArcCorp", "Area18", true), "Jade", None, MIN);
        for t in [2 * MIN, 2 * MIN + 4000] {
            tick(&dir, &foot(), "Jade", None, t);
        }
        for (t, a) in [
            ("where did i park", Ask::Where("")),
            ("where's my ship", Ask::Where("")),
            ("where did i leave my zeus", Ask::Where("zeus")),
            ("where's my zeus mark two", Ask::Where("zeus mark two")),
            ("where are my ships", Ask::All),
            ("take me back to my ship", Ask::Go("")),
            ("take me to my zeus", Ask::Go("zeus")),
        ] {
            assert_eq!(ask(t), Some(a), "{t}");
        }
        for t in ["where's my helmet", "where did i leave my arclight", "where is zeus", "take me to area 18", "where's my wing", "find a trade route", "where is the clinic"] {
            assert_eq!(ask(t), None, "{t}");
        }
        assert_eq!(answer(&dir, Ask::Where("zeus"), 21 * MIN), "You left your Zeus Mk II CL at Area18, in Stanton, 20 minutes ago.");
        let e = |v: &str, owner| LogEvent::VehicleDestroyed { utc_ms: 30 * MIN, vehicle: v.into(), driver: String::new(), cause: String::new(), level: 2, owner, reason: String::new() };
        hear(&dir, &e("RSI_Zeus_CL_123456", 7), "Jade", 5, 0);
        assert!(!answer(&dir, Ask::Where(""), 31 * MIN).contains("destroyed"), "somebody else's");
        hear(&dir, &e("RSI_Zeus_CL_123456", 5), "Jade", 5, 0);
        assert!(answer(&dir, Ask::Where(""), 40 * MIN).starts_with("Your Zeus Mk II CL was destroyed 10 minutes ago"));
        assert!(forget(&dir, 1));
        assert!(answer(&dir, Ask::All, 40 * MIN).starts_with("I haven't seen"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Where the ships are by the flights in $FLIGHTS.
    #[test]
    #[ignore]
    fn from_real_flights() {
        let Ok(f) = std::env::var("FLIGHTS") else { return };
        let dir = std::env::temp_dir().join("ss-parked-real");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        with(&dir, |_| ());
        let t = std::time::Instant::now();
        read_flights(dir.clone(), f.into());
        while !with(&dir, |s| s.book.read) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        println!("{:?}", t.elapsed());
        for s in list(&dir) {
            println!("{:32} {:60} landed {} {}", s.name, whereabouts(&s, &Data::default()), s.landed, chrono::DateTime::from_timestamp_millis(s.ms).unwrap());
        }
        println!("{}", answer(&dir, Ask::All, crate::timers::now_ms()));
        println!("{}", answer(&dir, Ask::Where("dragonfly"), crate::timers::now_ms()));
    }
}
