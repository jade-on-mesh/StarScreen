//! Friends: groups of players who share places and short messages (the server and the wire are in
//! ../friends). What's shared is what you pressed or typed: a place from StarMap, or the spot your own
//! /showlocation gave. Nothing from the game's telemetry is sent: not your ship, not where you are,
//! not the server you're on.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use friends::client::{In, Link, Out, ONLINE};
use friends::{clean, hex, random, unhex, Group};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};

use crate::fields_gen::id;
use crate::navcore as nc;
use crate::navigator::Target;
use crate::parked::Fix;
use crate::snapshot::Snapshot;
use crate::starmap::{Data, Poi, DATA};
use crate::wire::{truncate_utf8, Value};

/// Navigation knows shared places by numbers below this ("poi:-2000003").
pub const BASE: i64 = 2_000_000;
/// Said to be here this often; not heard for `GONE_S`, somebody's away.
const HELLO_S: u64 = 20;
const GONE_S: u64 = 50;
/// How long your position is waited for after Locate.
const WAIT_S: u64 = 25;
const MOST_GROUPS: usize = 12;
/// Stops of a plan that go along (what's sealed has a most of its own).
const MOST_STOPS: usize = 15;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// 32 hex digits.
    pub id: String,
    /// Who shared it.
    pub from: String,
    /// "Good mining", "Meet here"...
    pub what: String,
    /// The place's name, or the planet or moon for a spot.
    pub name: String,
    pub body: String,
    pub system: String,
    /// StarMap's own number for it, 0 for a spot.
    pub poi: i64,
    /// Latitude, longitude, height in meters, for a spot.
    pub pos: Option<[f64; 3]>,
    /// A plan for the evening: its stops, each its name, its planet or moon and StarMap's number.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stops: Vec<(String, String, i64)>,
    /// Meant for one of the group only (their name).
    pub to: String,
    /// Unix seconds.
    pub until: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Mine {
    /// The group's key.
    group: String,
    place: Place,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Book {
    pub name: String,
    pub groups: Vec<Group>,
    /// New places and messages said aloud.
    pub say: bool,
    /// The groups' server runs in here, while StarScreen is open.
    pub host: bool,
    mine: Vec<Mine>,
    /// Places you don't want to see: id and when they run out anyway.
    hidden: Vec<(String, i64)>,
    /// Friends met, by group key: name and when last heard (unix seconds).
    met: Vec<(String, String, i64)>,
}

impl Default for Book {
    fn default() -> Book {
        Book { name: String::new(), groups: Vec::new(), say: true, host: false, mine: Vec::new(), hidden: Vec::new(), met: Vec::new() }
    }
}

struct Joined {
    group: Group,
    link: Link,
    hello: Option<Instant>,
}

struct Shared {
    n: i64,
    group: String,
    own: bool,
    place: Place,
}

#[derive(Default)]
struct State {
    dir: PathBuf,
    book: Book,
    joined: Vec<Joined>,
    places: Vec<Shared>,
    next: i64,
    dirty: bool,
    stale: bool,
    /// The last few messages: when, group name, from, text.
    said: Vec<(i64, String, String, String)>,
    /// What the panels say next: goes up with each, and the words.
    note: (i32, String),
    /// How many of tonight's stops could be shared.
    plan: usize,
    /// Yours to share once Locate has said where: (what, to, until, groups).
    waiting: Option<(String, String, i64, Vec<String>, Instant)>,
    aloud: Vec<String>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Locate is wanted, for a spot to share.
static LOCATE: AtomicBool = AtomicBool::new(false);

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

impl State {
    /// Links for the groups there are, and none for those left.
    fn rejoin(&mut self) {
        let groups = if self.book.name.is_empty() { Vec::new() } else { self.book.groups.clone() };
        self.joined.retain(|j| groups.contains(&j.group));
        for g in groups {
            if !self.joined.iter().any(|j| j.group == g) {
                if let Some(link) = Link::start(&g) {
                    self.joined.push(Joined { group: g, link, hello: None });
                }
            }
        }
        let keys: Vec<String> = self.book.groups.iter().map(|g| g.key.clone()).collect();
        self.places.retain(|p| keys.contains(&p.group));
        self.book.mine.retain(|m| keys.contains(&m.group));
        self.book.met.retain(|m| keys.contains(&m.0));
        self.dirty = true;
        self.stale = true;
    }

    fn put(&mut self, group: &str, own: bool, place: Place) -> bool {
        if let Some(p) = self.places.iter_mut().find(|p| p.place.id == place.id && p.group == group) {
            // (Only who shared it may change it.)
            if p.place.from == place.from {
                self.stale |= p.place != place;
                p.place = place;
            }
            return false;
        }
        self.next += 1;
        self.places.push(Shared { n: self.next, group: group.to_owned(), own, place });
        self.stale = true;
        true
    }

    fn met(&mut self, group: &str, name: &str) {
        let t = now();
        match self.book.met.iter_mut().find(|m| m.0 == group && m.1 == name) {
            Some(m) => m.2 = t,
            None => {
                self.book.met.push((group.to_owned(), name.to_owned(), t));
                self.dirty = true;
            }
        }
    }

    fn send_mine(&self, j: &Joined) {
        for m in self.book.mine.iter().filter(|m| m.group == j.group.key) {
            send_place(j, &m.place);
        }
    }

    fn take(&mut self, key: &str, name: &str, i: In) {
        match i {
            In::Online => {
                if let Some(j) = self.joined.iter_mut().find(|j| j.group.key == key) {
                    j.hello = None;
                }
                if let Some(j) = self.joined.iter().find(|j| j.group.key == key) {
                    self.send_mine(j);
                }
            }
            In::Dropped(i) => {
                let i = hex(&i);
                self.places.retain(|p| !(p.place.id == i && p.group == key && !p.own));
                self.stale = true;
            }
            In::Kept(i, left, v) => {
                let Some(mut p) = read_place(&v) else { return };
                p.id = hex(&i);
                p.until = p.until.min(now() + i64::from(left) + 60);
                let mine = self.book.mine.iter().any(|m| m.place.id == p.id);
                let for_me = p.to.is_empty() || p.to == self.book.name;
                if mine || !for_me || self.book.hidden.iter().any(|h| h.0 == p.id) {
                    return;
                }
                let (line, note) = if p.stops.is_empty() {
                    (format!("{} shared a place: {}, {}.", p.from, p.what, near(&p)), format!("{}: {}, {}", p.from, p.what, p.name))
                } else {
                    (format!("{} shared a plan for tonight: {}.", p.from, stops_words(p.stops.len())), format!("{} shared a plan: {}", p.from, stops_words(p.stops.len())))
                };
                if self.put(key, false, p) {
                    self.note(&note);
                    if self.book.say {
                        self.aloud.push(line);
                    }
                }
            }
            In::Live(v) => {
                let s = |k: &str, n| clean(v[k].as_str().unwrap_or(""), n);
                let from = s("from", 24);
                // (A clock far off, or something old played again.)
                if from.is_empty() || from == self.book.name || now().abs_diff(v["at"].as_i64().unwrap_or(0)) > 120 {
                    return;
                }
                match v["t"].as_str() {
                    Some("here") => self.met(key, &from),
                    Some("say") => {
                        let (text, to) = (s("text", 60), s("to", 24));
                        self.met(key, &from);
                        if text.is_empty() || !(to.is_empty() || to == self.book.name) {
                            return;
                        }
                        self.said.push((now(), name.to_owned(), from.clone(), text.clone()));
                        let n = self.said.len().saturating_sub(20);
                        self.said.drain(..n);
                        self.note(&format!("{from}: {text}"));
                        if self.book.say {
                            self.aloud.push(format!("{from} says: {text}."));
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// A friend by a name as it was said or cut short: the groups they're in, and the name itself.
    fn friend(&self, said: &str) -> Option<(Vec<String>, String)> {
        let q = plain(said);
        if q.is_empty() {
            return None;
        }
        let names: Vec<&String> = self.book.met.iter().map(|m| &m.1).collect();
        let one = |f: &dyn Fn(&str) -> bool| {
            let mut v: Vec<&String> = names.iter().copied().filter(|n| f(n)).collect();
            v.sort();
            v.dedup();
            (v.len() == 1).then(|| v[0].clone())
        };
        let name = one(&|n| n == said).or_else(|| one(&|n| plain(n) == q)).or_else(|| one(&|n| ending(&plain(n)) == ending(&q))).or_else(|| one(&|n| q.chars().count() > 4 && plain(n).starts_with(&q))).or_else(|| one(&|n| off(&plain(n), &q) <= q.chars().count() / 4))?;
        Some((self.book.met.iter().filter(|m| m.1 == name).map(|m| m.0.clone()).collect(), name))
    }

    fn group(&self, said: &str) -> Option<&str> {
        let q = plain(said.strip_prefix("the ").unwrap_or(said));
        self.book.groups.iter().map(|g| g.name.as_str()).find(|n| !q.is_empty() && plain(n.strip_prefix("The ").unwrap_or(n)) == q)
    }

    fn note(&mut self, t: &str) {
        self.note = (self.note.0.wrapping_add(1), truncate_utf8(t, 63).to_owned());
    }

    fn online(&self, group: &str) -> Vec<String> {
        let t = now();
        let mut v: Vec<String> = self.book.met.iter().filter(|m| m.0 == group && t - m.2 <= GONE_S as i64).map(|m| m.1.clone()).collect();
        v.sort_by_key(|n| n.to_lowercase());
        v
    }

    fn remove(&mut self, n: i64) -> bool {
        let Some(i) = self.places.iter().position(|p| p.n == n) else { return false };
        let p = self.places.remove(i);
        if p.own {
            self.book.mine.retain(|m| m.place.id != p.place.id);
            if let (Some(j), Some(i)) = (self.joined.iter().find(|j| j.group.key == p.group), unhex(&p.place.id)) {
                j.link.send(Out::Drop(i));
            }
        } else {
            self.book.hidden.push((p.place.id, p.place.until));
        }
        self.dirty = true;
        self.stale = true;
        true
    }

    /// The groups meant: these keys, or all of them.
    fn meant(&self, keys: &[String]) -> Vec<String> {
        self.book.groups.iter().map(|g| g.key.clone()).filter(|k| keys.is_empty() || keys.contains(k)).collect()
    }

    fn share(&mut self, keys: &[String], place: &Place) {
        for k in self.meant(keys) {
            let p = Place { id: hex(&random::<16>()), from: self.book.name.clone(), ..place.clone() };
            if let Some(j) = self.joined.iter().find(|j| j.group.key == k) {
                send_place(j, &p);
            }
            self.book.mine.push(Mine { group: k.clone(), place: p.clone() });
            self.put(&k, true, p);
        }
        self.dirty = true;
    }
}

fn plain(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// "Vexa" is often heard as "Vexer".
fn ending(s: &str) -> String {
    ["er", "ah", "ar", "or"].iter().find_map(|e| s.strip_suffix(e)).map_or_else(|| s.to_owned(), |b| format!("{b}a"))
}

/// How many letters apart two names are.
fn off(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut before = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let v = (before + usize::from(x != *y)).min(row[j] + 1).min(row[j + 1] + 1);
            before = std::mem::replace(&mut row[j + 1], v);
        }
    }
    row[b.len()]
}

fn send_place(j: &Joined, p: &Place) {
    let left = p.until - now();
    if let (Some(i), true) = (unhex(&p.id), left > 0) {
        j.link.send(Out::Keep(i, left as u32, json!({"t": "place", "place": p})));
    }
}

/// A place as it came in, nothing in it taken on trust.
fn read_place(v: &J) -> Option<Place> {
    if v["t"] != "place" {
        return None;
    }
    let mut p: Place = serde_json::from_value(v["place"].clone()).ok()?;
    for (s, n) in [(&mut p.from, 24), (&mut p.what, 40), (&mut p.name, 48), (&mut p.body, 48), (&mut p.system, 24), (&mut p.to, 24)] {
        *s = clean(s, n);
    }
    p.poi = p.poi.max(0);
    p.stops.truncate(MOST_STOPS);
    for x in &mut p.stops {
        *x = (clean(&x.0, 40), clean(&x.1, 40), x.2.max(0));
    }
    p.stops.retain(|x| !x.0.is_empty());
    p.pos = p.pos.filter(|[la, lo, h]| la.abs() <= 90.0 && lo.abs() <= 360.0 && h.abs() < 1.0e8);
    (!p.from.is_empty() && !p.name.is_empty()).then_some(p)
}

fn near(p: &Place) -> String {
    if p.body.is_empty() || p.body == p.name { p.name.clone() } else { format!("{}, {}", p.name, p.body) }
}

fn with<R>(dir: &Path, f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().expect("friends");
    if g.as_ref().is_none_or(|s| s.dir != dir) {
        let book: Book = std::fs::read(dir.join("friends.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut s = State { dir: dir.to_path_buf(), book, ..Default::default() };
        for m in s.book.mine.clone() {
            s.put(&m.group, true, m.place);
        }
        s.rejoin();
        s.dirty = false;
        *g = Some(s);
    }
    let s = g.as_mut().expect("friends");
    let r = f(s);
    if std::mem::take(&mut s.dirty) {
        let tmp = s.dir.join("friends.json.new");
        if let Err(e) = serde_json::to_vec_pretty(&s.book).map_err(std::io::Error::from).and_then(|j| std::fs::write(&tmp, j)).and_then(|()| std::fs::rename(&tmp, s.dir.join("friends.json"))) {
            tracing::warn!("friends.json: {e}");
        }
    }
    r
}

/// Every tick. True: Locate is wanted (a spot is waiting to be shared).
pub fn tick(dir: &Path, fix: Option<&Fix>) -> bool {
    // (StarMap is always locked before this: never the other way round.)
    let system = fix.and_then(|f| DATA.lock().expect("starmap").container(&f.body).map(|c| c.body.system.clone())).unwrap_or_default();
    let plan = plan_stops(dir).len();
    let host = with(dir, |s| s.book.host);
    hosting(dir, host);
    let aloud = with(dir, |s| {
        s.plan = plan;
        let mut got = Vec::new();
        for j in &mut s.joined {
            while let Ok(i) = j.link.inbox.try_recv() {
                got.push((j.group.key.clone(), j.group.name.clone(), i));
            }
            if j.link.state() == ONLINE && j.hello.is_none_or(|t| t.elapsed() >= Duration::from_secs(HELLO_S)) {
                j.hello = Some(Instant::now());
                j.link.send(Out::Live(json!({"t": "here", "at": now(), "from": s.book.name})));
            }
        }
        for (k, n, i) in got {
            s.take(&k, &n, i);
        }
        // What has run out.
        let t = now();
        let n = s.places.len();
        s.places.retain(|p| p.place.until > t);
        s.stale |= s.places.len() != n;
        let n = s.book.mine.len() + s.book.hidden.len();
        s.book.mine.retain(|m| m.place.until > t);
        s.book.hidden.retain(|h| h.1 > t);
        s.dirty |= s.book.mine.len() + s.book.hidden.len() != n;
        // A spot waiting for its position.
        if let Some((what, to, until, keys, at)) = s.waiting.clone() {
            let since = at.elapsed().as_secs();
            if let Some(f) = fix.filter(|f| f.age_s <= since as i64 + 2) {
                s.waiting = None;
                s.share(&keys, &Place { what, name: f.body.clone(), body: f.body.clone(), system: system.clone(), pos: Some(f.pos), to, until, ..Default::default() });
                s.note("Shared this spot");
                s.aloud.push("Shared this spot.".into());
            } else if since > WAIT_S {
                s.waiting = None;
                s.note("Couldn't get your position");
                s.aloud.push("I couldn't get your position, so nothing was shared.".into());
            }
        }
        (!s.aloud.is_empty()).then(|| std::mem::take(&mut s.aloud).join(" "))
    });
    if let Some(l) = aloud {
        let mut g = crate::voice::SAY_LATER.lock().expect("say later");
        *g = Some(g.take().map_or(l.clone(), |had| format!("{had} {l}")));
    }
    show(dir);
    LOCATE.swap(false, Ordering::Relaxed)
}

fn poi(p: &Shared, d: &Data) -> Option<Poi> {
    let c = d.container(&p.place.body)?;
    let [lat, lon, h] = p.place.pos?;
    Some(Poi { id: -(BASE + p.n), name: p.place.what.clone(), kind: format!("From {}", p.place.from), qt_marker: -1, system: c.body.system.clone(), planet: c.body.name.clone(), lat, lon, height_m: h, local_km: nc::local_km(lat, lon, (c.body.radius_m + h) / 1000.0), ..Default::default() })
}

fn show(dir: &Path) {
    let mut d = DATA.lock().expect("starmap");
    with(dir, |s| {
        // (StarMap's list came after the places: they're put in again.)
        let due = std::mem::take(&mut s.stale) || (d.friends.is_empty() && !d.containers.is_empty() && s.places.iter().any(|p| p.place.pos.is_some()));
        if due {
            d.friends = s.places.iter().filter_map(|p| poi(p, &d)).collect();
        }
    });
}

/// What Navigation leads to for one: the place itself, the spot, or the planet or moon it's on.
pub fn target(n: i64, d: &Data) -> Option<Target> {
    let g = STATE.lock().expect("friends");
    let p = g.as_ref()?.places.iter().find(|p| p.n == n)?.place.clone();
    drop(g);
    if p.pos.is_some() && d.poi(-(BASE + n)).is_some() {
        return Some(Target::Poi(-(BASE + n)));
    }
    // (A plan: its first stop.)
    match p.stops.first() {
        Some((name, body, poi)) => find(name, body, "", *poi, d),
        None => find(&p.name, &p.body, &p.system, p.poi, d),
    }
}

/// By number when it's the same place in this StarMap, else by its name.
fn find(name: &str, body: &str, system: &str, poi: i64, d: &Data) -> Option<Target> {
    let same = |x: &&Poi| x.name.eq_ignore_ascii_case(name) && (system.is_empty() || x.system.eq_ignore_ascii_case(system));
    if let Some(x) = d.poi(poi).filter(same).or_else(|| d.pois.iter().find(same)) {
        return Some(Target::Poi(x.id));
    }
    let c = d.container(name).or_else(|| d.container(body))?;
    Some(Target::Body(c.id))
}

fn stops_words(n: usize) -> String {
    format!("{n} stop{}", if n == 1 { "" } else { "s" })
}

/// The newest first: number, what, where and from whom.
pub fn rows() -> Vec<(i64, String, String)> {
    let g = STATE.lock().expect("friends");
    g.as_ref().map_or_else(Vec::new, |s| s.places.iter().rev().map(|p| (p.n, p.place.what.clone(), format!("{}, {}", if p.own { "you" } else { &p.place.from }, p.place.name))).collect())
}

/// How long something is there still: "3 h left".
fn left(until: i64) -> String {
    let m = (until - now()).max(0) / 60;
    match m {
        0..=59 => format!("{m} min left"),
        60..=1439 => format!("{} h left", m / 60),
        _ => format!("{} days left", m / 1440),
    }
}

/// For the deck.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glance {
    /// Group names; empty when there's none.
    pub groups: Vec<String>,
    pub online: Vec<String>,
    /// Number, what, where and from whom, how long.
    pub places: Vec<(i64, String, String, String)>,
    pub last: String,
}

pub fn glance() -> Glance {
    let g = STATE.lock().expect("friends");
    let Some(s) = g.as_ref().filter(|s| !s.joined.is_empty()) else { return Glance::default() };
    let mut online: Vec<String> = s.joined.iter().flat_map(|j| s.online(&j.group.key)).collect();
    online.sort_by_key(|n| n.to_lowercase());
    online.dedup();
    Glance {
        groups: s.joined.iter().map(|j| j.group.name.clone()).collect(),
        online,
        places: s.places.iter().rev().map(|p| (p.n, p.place.what.clone(), format!("{}. From {}", near(&p.place), if p.own { "you" } else { &p.place.from }), left(p.place.until))).collect(),
        last: s.said.iter().rfind(|m| !m.2.is_empty()).filter(|m| now() - m.0 < 300).map(|m| format!("{}: {}", m.2, m.3)).unwrap_or_default(),
    }
}

/// The WING page, when nothing else fills it: who's there and the last message.
pub fn publish(snap: &mut Snapshot) {
    let g = STATE.lock().expect("friends");
    let Some(s) = g.as_ref().filter(|s| !s.joined.is_empty()) else { return };
    let up = s.joined.iter().filter(|j| j.link.state() == ONLINE).count();
    snap.put(id::WING_SRC, Value::U8(1));
    snap.put(id::WING_STATE, Value::U8(if up > 0 { 2 } else { 1 }));
    let names: Vec<&str> = s.joined.iter().map(|j| j.group.name.as_str()).collect();
    snap.put(id::WING_NAME, Value::Str(truncate_utf8(&names.join(", "), 40).to_owned()));
    let t = now();
    let mut on: Vec<(&String, i64)> = s.book.met.iter().filter(|m| t - m.2 <= GONE_S as i64).map(|m| (&m.1, t - m.2)).collect();
    on.sort_by_key(|m| m.0.to_lowercase());
    on.dedup_by(|a, b| a.0 == b.0);
    snap.put(id::WING_N, Value::I32(on.len() as i32));
    for i in 0..6 {
        snap.put(id::WING0 + i, on.get(i as usize).map_or(Value::Absent, |(n, ago)| Value::Str(format!("{n}|{ago}"))));
    }
}

/// A shared place for the panels: "n|1 yours, 2 a plan|what|where|from|how long", 63 bytes at most.
fn line(p: &Shared) -> String {
    let cut = |s: &str, n| truncate_utf8(s, n).trim_end().replace('|', "/");
    let (what, wh) = if p.place.stops.is_empty() { (p.place.what.clone(), p.place.name.clone()) } else { ("A plan for tonight".into(), stops_words(p.place.stops.len())) };
    let ends = format!("|{}|{}", cut(&p.place.from, 13), left(p.place.until).trim_end_matches(" left"));
    let head = format!("{}|{}|{}|", p.n, u8::from(p.own) | u8::from(!p.place.stops.is_empty()) << 1, cut(&what, 18));
    format!("{head}{}{ends}", cut(&wh, 63usize.saturating_sub(head.len() + ends.len())))
}

/// The shared places on the WING page, whoever else's wing is on it.
pub fn panels(snap: &mut Snapshot) {
    let g = STATE.lock().expect("friends");
    let Some(s) = g.as_ref().filter(|s| !s.joined.is_empty()) else {
        snap.put(id::FRIENDS_ON, Value::U8(0));
        return;
    };
    let up = s.joined.iter().any(|j| j.link.state() == ONLINE);
    snap.put(id::FRIENDS_ON, Value::U8(1 + u8::from(up)));
    // (Fifteen bytes each: four of them fit.)
    let names: Vec<String> = s.book.groups.iter().take(4).map(|g| truncate_utf8(&g.name, 15).trim_end().replace('|', "/")).collect();
    snap.put(id::FRIENDS_GROUPS, Value::Str(names.join("|")));
    snap.put(id::FRIENDS_N, Value::I32(s.places.len() as i32));
    snap.put(id::FRIENDS_NOTE, Value::Str(s.note.1.clone()));
    snap.put(id::FRIENDS_SAID, Value::I32(s.note.0));
    snap.put(id::FRIENDS_PLAN, Value::I32(s.plan as i32));
    for i in 0..6 {
        snap.put(id::FRIEND_PLACE0 + i, s.places.iter().rev().nth(i as usize).map_or(Value::Absent, |p| Value::Str(line(p))));
    }
}

// ---- What you do ------------------------------------------------------------------------------------

/// When "tonight" ends: six in the morning.
pub fn tonight() -> i64 {
    use chrono::{Duration as D, Local, Timelike};
    let t = Local::now();
    let day = if t.hour() < 6 { t.date_naive() } else { t.date_naive() + D::days(1) };
    day.and_hms_opt(6, 0, 0).and_then(|x| x.and_local_timezone(Local).earliest()).map_or_else(|| now() + 8 * 3600, |x| x.timestamp())
}

/// A message to everybody (or one of them), in all your groups or these.
pub fn say(dir: &Path, text: &str, to: &str, keys: &[String]) -> bool {
    let text = clean(text, 60);
    with(dir, |s| {
        let keys = s.meant(keys);
        let v = json!({"t": "say", "at": now(), "from": s.book.name, "to": clean(to, 24), "text": text});
        let mut sent = false;
        for j in s.joined.iter().filter(|j| keys.contains(&j.group.key) && j.link.state() == ONLINE) {
            // (To one friend: only through groups that friend is in.)
            if to.is_empty() || s.book.met.iter().any(|m| m.0 == j.group.key && m.1 == to) {
                j.link.send(Out::Live(v.clone()));
                sent = true;
            }
        }
        if sent && !text.is_empty() {
            let g = s.book.groups.iter().find(|g| keys.contains(&g.key)).map(|g| g.name.clone()).unwrap_or_default();
            s.said.push((now(), g, String::new(), if to.is_empty() { text.clone() } else { format!("{text} (to {to})") }));
        }
        sent && !text.is_empty()
    })
}

/// Shares a place Navigation knows ("poi:123", "body:4"). Err says why not.
pub fn share_key(dir: &Path, key: &str, what: &str, to: &str, until: i64, keys: &[String]) -> Result<(), String> {
    let place = {
        let d = DATA.lock().expect("starmap");
        match Target::parse(key) {
            // (Below nought: a spot a friend shared, passed on.)
            Some(Target::Poi(n)) if n > 0 || n < -BASE => d.poi(n).map(|p| Place { name: if n > 0 { clean(&p.name, 48) } else { clean(&p.planet, 48) }, body: p.planet.clone(), system: p.system.clone(), poi: n.max(0), pos: (n < 0).then_some([p.lat, p.lon, p.height_m]), ..Default::default() }),
            Some(Target::Body(n)) => d.container_by_id(n).map(|c| Place { name: c.body.name.clone(), body: c.body.name.clone(), system: c.body.system.clone(), ..Default::default() }),
            // Your ships' places come from the game itself, and a find's position may: they stay here.
            Some(_) => return Err("Only places on StarMap can be shared, or the spot you're standing on".into()),
            None => None,
        }
    }
    .ok_or("That place isn't on StarMap")?;
    with(dir, |s| {
        if s.book.name.is_empty() || s.book.groups.is_empty() {
            return Err("Join a group first".into());
        }
        s.share(keys, &Place { what: some(what, "A place"), to: clean(to, 24), until: until.min(now() + i64::from(friends::MAX_KEEP_S)), ..place });
        Ok(())
    })
}

/// Tonight's stops that can go along: places on StarMap, their names only.
fn plan_stops(dir: &Path) -> Vec<(String, String, i64)> {
    let stops = crate::plan::now(dir).0.stops;
    let d = DATA.lock().expect("starmap");
    let of = |s: &crate::plan::Stop| match Target::parse(&s.key)? {
        Target::Poi(n) if n > 0 => d.poi(n).map(|p| (clean(&p.name, 40), clean(&p.planet, 40), n)),
        Target::Body(n) => d.container_by_id(n).map(|c| (clean(&c.body.name, 40), clean(&c.body.name, 40), 0)),
        _ => None,
    };
    stops.iter().filter(|s| !s.done).filter_map(of).take(MOST_STOPS).collect()
}

/// Shares tonight's plan: the places on it, not what you do there. How many went.
pub fn share_plan(dir: &Path, to: &str, until: i64, keys: &[String]) -> Result<usize, String> {
    let stops = plan_stops(dir);
    if stops.is_empty() {
        return Err("There's nothing on tonight's plan that can be shared".into());
    }
    with(dir, |s| {
        if s.book.name.is_empty() || s.book.groups.is_empty() {
            return Err("Join a group first".into());
        }
        let n = stops.len();
        // (One plan of yours at a time: the new one takes the old one's place.)
        let old: Vec<i64> = s.places.iter().filter(|p| p.own && !p.place.stops.is_empty()).map(|p| p.n).collect();
        for n in old {
            s.remove(n);
        }
        s.share(keys, &Place { what: "Tonight's plan".into(), name: stops_words(n), stops, to: clean(to, 24), until: until.min(now() + i64::from(friends::MAX_KEEP_S)), ..Default::default() });
        Ok(n)
    })
}

/// Shares where you stand, once Locate has said where that is.
pub fn share_here(dir: &Path, what: &str, to: &str, until: i64, keys: &[String]) -> bool {
    with(dir, |s| {
        if s.book.name.is_empty() || s.book.groups.is_empty() {
            return false;
        }
        s.waiting = Some((some(what, "Meet here"), clean(to, 24), until.min(now() + i64::from(friends::MAX_KEEP_S)), keys.to_vec(), Instant::now()));
        LOCATE.store(true, Ordering::Relaxed);
        true
    })
}

fn some(s: &str, or: &str) -> String {
    Some(clean(s, 40)).filter(|s| !s.is_empty()).unwrap_or_else(|| or.into())
}

/// Takes your own place back from everybody, or somebody else's out of your sight.
pub fn remove(dir: &Path, n: i64) -> bool {
    with(dir, |s| s.remove(n))
}

/// Puts a shared place, or a shared plan's stops, on tonight's plan. What became of it, in words.
pub fn to_tonight(dir: &Path, n: i64) -> Option<String> {
    if crate::tonight::trade_run(dir) {
        return Some("A trade run is on: stop that first".into());
    }
    let (from, stops) = STATE.lock().expect("friends").as_ref()?.places.iter().find(|p| p.n == n).map(|p| (p.place.from.clone(), p.place.stops.clone()))?;
    if !stops.is_empty() {
        let found: Vec<(String, String)> = {
            let d = DATA.lock().expect("starmap");
            stops.iter().filter_map(|(name, body, poi)| find(name, body, "", *poi, &d).map(|t| (t.key(), name.clone()))).collect()
        };
        return Some(crate::tonight::join(dir, &from, found, stops.len()));
    }
    let t = target(n, &DATA.lock().expect("starmap"))?;
    let name = STATE.lock().expect("friends").as_ref()?.places.iter().find(|p| p.n == n).map(|p| p.place.name.clone())?;
    Some(crate::tonight::add_place(dir, t.key(), &name))
}

pub fn lead(n: i64) -> bool {
    let t = target(n, &DATA.lock().expect("starmap"));
    t.map(|t| crate::navigator::APP_CMDS.lock().expect("nav cmds").push(crate::navigator::Cmd::Set(t))).is_some()
}

// ---- On the panels ----------------------------------------------------------------------------------

/// What was touched on the WING page, until the next tick.
pub static TOUCHED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Does what was touched. `dest` is where Navigation leads.
pub fn touched(dir: &Path, dest: Option<String>) {
    let ops = std::mem::take(&mut *TOUCHED.lock().expect("friends touched"));
    for op in ops {
        let r = panel(dir, &op, dest.as_deref());
        let t = r.unwrap_or_else(|e| e);
        if !t.is_empty() {
            with(dir, |s| s.note(&t));
        }
    }
}

fn panel(dir: &Path, op: &str, dest: Option<&str>) -> Result<String, String> {
    const SAY: [&str; 4] = ["On my way", "Ready", "Need a hand", "Help!"];
    const WHAT: [&str; 4] = ["Meet here", "Good mining", "Loot", "Danger"];
    const GONE: &str = "That place is gone already";
    let (op, arg) = op.split_once('_').unwrap_or((op, ""));
    let n: i64 = arg.parse().unwrap_or(-1);
    match op {
        "go" => lead(n).then(|| "Course set".into()).ok_or("Navigation can't find that place".into()),
        "plan" => to_tonight(dir, n).ok_or("Navigation can't find that place".into()),
        "off" => remove(dir, n).then(String::new).ok_or(GONE.into()),
        "say" => {
            let t = usize::try_from(n).ok().and_then(|n| SAY.get(n)).ok_or("?")?;
            say(dir, t, "", &[]).then(|| format!("Sent: {t}")).ok_or("Not sent: no group is connected".into())
        }
        // Which place, what it is, how long, to whom; then one friend's name.
        "share" => {
            let d: Vec<usize> = arg.chars().take(4).filter_map(|c| c.to_digit(10)).map(|d| d as usize).collect();
            let [place, what, hours, who] = d[..] else { return Err("?".into()) };
            let what = WHAT.get(what).copied().unwrap_or("");
            let until = match hours {
                0 => now() + 3600,
                2 => now() + 7 * 86400,
                3 => now() + i64::from(friends::MAX_KEEP_S),
                _ => tonight(),
            };
            let (keys, to) = match who {
                0 => (vec![], String::new()),
                1..=4 => (vec![with(dir, |s| s.book.groups.get(who - 1).map(|g| g.key.clone())).ok_or("You've left that group")?], String::new()),
                _ => {
                    let name = arg[4..].trim_end_matches('\u{FFFD}');
                    let (keys, to) = with(dir, |s| s.friend(name)).ok_or("That friend isn't in your groups")?;
                    (keys, to)
                }
            };
            let to = to.as_str();
            let whom = if to.is_empty() { String::new() } else { format!(" with {to}") };
            match place {
                0 => share_here(dir, what, to, until, &keys).then(|| "Finding where you are...".into()).ok_or("Join a group first".into()),
                1 => share_key(dir, dest.ok_or("No destination set")?, what, to, until, &keys).map(|()| format!("Shared{whom}")),
                _ => share_plan(dir, to, until, &keys).map(|n| format!("Shared tonight's plan{whom}: {}", stops_words(n))),
            }
        }
        _ => Err("?".into()),
    }
}

// ---- By voice ---------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// What friends have shared.
    What,
    Online,
    /// The words, and to whom ("" everybody).
    Say(&'static str, &'static str),
    /// Where you stand: what it is, to whom, hours (0 tonight).
    Here(&'static str, &'static str, i64),
    /// Where Navigation leads.
    Dest(&'static str, i64),
    /// A place by its name.
    Place(&'static str, &'static str, i64),
    Plan(&'static str),
    /// Join a friend's plan ("" the newest).
    Join(&'static str),
    /// Be led to what somebody shared ("" the newest).
    Go(&'static str),
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

/// Everybody, or somebody: "my friends", "Red Wing", "Vexa". None when it's nobody you share with.
fn whom(t: &str) -> Option<&'static str> {
    let t = t.trim();
    if matches!(t, "my friends" | "friends" | "everybody" | "everyone" | "my group" | "the group" | "my groups" | "all my friends" | "my friends online") {
        return Some("");
    }
    let t = t.strip_prefix("my friend ").unwrap_or(t);
    let g = STATE.lock().expect("friends");
    let s = g.as_ref()?;
    s.friend(t).map(|f| leak(&f.1)).or_else(|| s.group(t).map(leak))
}

/// "Tell Vexa I'm on my way", "share this spot with my friends as good mining" (folded).
pub fn ask(t: &str) -> Option<Ask> {
    match t {
        "what did my friends share" | "what have my friends shared" | "what's shared with me" | "are there any shared places" | "any shared places" | "list the shared places" | "what places did my friends share" | "read the shared places" | "show me what my friends shared" => return Some(Ask::What),
        "who's online" | "who is online" | "which friends are online" | "which of my friends are online" | "are any of my friends online" | "are any friends online" | "who's on" | "is anyone online" | "is anybody online" => return Some(Ask::Online),
        "take me to the shared place" | "take me to the last shared place" | "set a course for the shared place" | "take me to what my friends shared" => return Some(Ask::Go("")),
        "join the shared plan" | "join my friend's plan" | "join my friends' plan" | "join my friends plan" => return Some(Ask::Join("")),
        _ => {}
    }
    // A message.
    for v in ["tell ", "message ", "send a message to ", "let "] {
        let Some(r) = t.strip_prefix(v) else { continue };
        // (The longest name that's somebody's: "Vexa Prime I'm here".)
        let cuts: Vec<usize> = r.match_indices(' ').map(|m| m.0).take(5).collect();
        for i in cuts.into_iter().rev() {
            let (who, text) = (&r[..i], r[i..].trim());
            let text = if v == "let " { text.strip_prefix("know ").unwrap_or("") } else { text };
            let text = ["that ", "saying "].iter().find_map(|p| text.strip_prefix(p)).unwrap_or(text);
            if !text.is_empty() {
                if let Some(w) = whom(who) {
                    return Some(Ask::Say(leak(&sentence(text)), w));
                }
            }
        }
        return None;
    }
    // A friend's place or plan.
    for v in ["take me to ", "set a course for ", "set course for ", "guide me to ", "navigate to "] {
        let who = |r: &str| [" place", " spot", " shared place", " shared spot"].iter().find_map(|e| r.strip_suffix(e)).and_then(|w| w.strip_suffix("'s")).map(str::to_owned).or_else(|| r.strip_prefix("what ").and_then(|r| r.strip_suffix(" shared")).map(str::to_owned));
        if let Some(w) = t.strip_prefix(v).and_then(who).and_then(|w| whom(w.trim_end_matches(" shared"))) {
            return Some(Ask::Go(w));
        }
    }
    if let Some(w) = t.strip_prefix("join ").and_then(|r| [" plan for tonight", " plan"].iter().find_map(|e| r.strip_suffix(e))).and_then(|w| w.strip_suffix("'s")).and_then(whom) {
        return Some(Ask::Join(w));
    }
    // Sharing: "share X [with WHO] [as WHAT] [for an hour]", the last three in any order.
    let mut r = t.strip_prefix("share ")?.to_owned();
    let (mut to, mut what, mut hours, mut clear) = (None, String::new(), 0, false);
    loop {
        if let Some((a, h)) = [(" for an hour", 1), (" for one hour", 1), (" for tonight", 0), (" for the evening", 0), (" for a day", 24), (" for a week", 168)].iter().find_map(|(e, h)| r.strip_suffix(e).map(|a| (a.to_owned(), *h))) {
            (r, hours) = (a, h);
            continue;
        }
        let (w, a) = (r.rfind(" with "), r.rfind(" as "));
        if let Some(i) = w.filter(|i| to.is_none() && a.is_none_or(|a| a < *i)) {
            // ("With" somebody unknown isn't a share.)
            to = Some(whom(&r[i + 6..])?);
            r.truncate(i);
            clear = true;
            continue;
        }
        if let Some(i) = a.filter(|_| what.is_empty()) {
            what = sentence(r[i + 4..].trim_start_matches("a ").trim());
            r.truncate(i);
            continue;
        }
        break;
    }
    let to = to.unwrap_or("");
    match r.as_str() {
        "this spot" | "this place" | "my spot" | "my position" | "my location" | "where i am" | "where i'm standing" | "where i stand" | "this location" | "this position" => Some(Ask::Here(leak(&what), to, hours)),
        "my destination" | "the destination" | "our destination" | "where i'm going" | "where i'm heading" => Some(Ask::Dest(to, hours)),
        "tonight's plan" | "tonights plan" | "the plan" | "my plan" | "our plan" | "the evening plan" | "my plan for tonight" | "the plan for tonight" => Some(Ask::Plan(to)),
        // (Anything else only when it says with whom: "share the loot" isn't for us.)
        p if clear => Some(Ask::Place(leak(p), to, hours)),
        _ => None,
    }
}

/// As it's written: "i'm on my way" to "I'm on my way".
fn sentence(t: &str) -> String {
    let t = t.split(' ').map(|w| if w == "i" || w.starts_with("i'") { w.replacen('i', "I", 1) } else { w.to_owned() }).collect::<Vec<_>>().join(" ");
    let mut c = t.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

const NONE_YET: &str = "You're not in a group yet. Start one, or join a friend's, in the app under Options, Wing.";

/// Does it, and says what came of it.
pub fn answer(dir: &Path, a: Ask, dest: Option<String>) -> String {
    let gl = glance();
    if gl.groups.is_empty() {
        return NONE_YET.into();
    }
    let hours = |h: i64| if h > 0 { now() + h * 3600 } else { tonight() };
    // One friend, one group, or everybody.
    let meant = |w: &str| -> (Vec<String>, String, String) {
        if w.is_empty() {
            return (vec![], String::new(), if gl.groups.len() == 1 { gl.groups[0].clone() } else { "your friends".into() });
        }
        with(dir, |s| match s.friend(w) {
            Some((k, n)) => (k, n.clone(), n),
            None => (s.book.groups.iter().filter(|g| g.name == w).map(|g| g.key.clone()).collect(), String::new(), w.to_owned()),
        })
    };
    // Somebody's, or anybody's but your own; the newest.
    let theirs = |w: &str, plan: bool| {
        let g = STATE.lock().expect("friends");
        g.as_ref().and_then(|s| s.places.iter().rev().find(|p| !p.own && p.place.stops.is_empty() != plan && (w.is_empty() || p.place.from == w || s.book.groups.iter().any(|g| g.key == p.group && g.name == w))).map(|p| (p.n, p.place.clone())))
    };
    match a {
        Ask::What => {
            let g = STATE.lock().expect("friends");
            let all: Vec<&Shared> = g.as_ref().map(|s| s.places.iter().rev().filter(|p| !p.own).collect()).unwrap_or_default();
            if all.is_empty() {
                return "Your friends haven't shared anything right now.".into();
            }
            let mut t: Vec<String> = all.iter().take(3).map(|p| if p.place.stops.is_empty() { format!("{} shared {}: {}.", p.place.from, near(&p.place), p.place.what) } else { format!("{} shared a plan with {}: {}.", p.place.from, stops_words(p.place.stops.len()), p.place.stops.iter().take(4).map(|s| s.0.as_str()).collect::<Vec<_>>().join(", ")) }).collect();
            if all.len() > 3 {
                t.push(format!("And {} more, on the Wing page.", all.len() - 3));
            }
            t.join(" ")
        }
        Ask::Online => match gl.online.as_slice() {
            [] => "None of your friends is online.".into(),
            [one] => format!("{one} is online."),
            [all @ .., last] => format!("{} and {last} are online.", all.join(", ")),
        },
        Ask::Say(text, w) => {
            let (keys, to, name) = meant(w);
            // (Read back: what was heard is what went.)
            if say(dir, text, &to, &keys) { format!("Sent to {name}: {text}.") } else { "That wasn't sent: the group isn't connected.".into() }
        }
        Ask::Here(what, w, h) => {
            let (keys, to, name) = meant(w);
            if share_here(dir, what, &to, hours(h), &keys) { format!("Sharing this spot with {name}.") } else { NONE_YET.into() }
        }
        Ask::Dest(w, h) => {
            let (keys, to, name) = meant(w);
            let Some(k) = dest else { return "There's no destination set.".into() };
            share_key(dir, &k, "Meet here", &to, hours(h), &keys).map_or_else(|e| format!("{e}."), |()| format!("Shared your destination with {name}."))
        }
        Ask::Place(p, w, h) => {
            let (keys, to, name) = meant(w);
            let Some((k, place)) = crate::navigator::place_said(p) else { return format!("StarMap has no place called {p}, so nothing was shared.") };
            share_key(dir, &k, "", &to, hours(h), &keys).map_or_else(|e| format!("{e}."), |()| format!("Shared {place} with {name}."))
        }
        Ask::Plan(w) => {
            let (keys, to, name) = meant(w);
            share_plan(dir, &to, tonight(), &keys).map_or_else(|e| format!("{e}."), |n| format!("Shared tonight's plan with {name}: {}.", stops_words(n)))
        }
        Ask::Join(w) => match theirs(w, true) {
            Some((n, _)) => to_tonight(dir, n).map_or_else(|| "None of those places is on StarMap.".into(), |t| format!("{t}.")),
            None => format!("{} shared a plan.", if w.is_empty() { "Nobody has".into() } else { format!("{w} hasn't") }),
        },
        Ask::Go(w) => match theirs(w, false) {
            Some((n, p)) if lead(n) => format!("Course set for {}, from {}.", near(&p), p.from),
            Some((_, p)) => format!("Navigation can't find {}.", near(&p)),
            None => format!("{} shared a place.", if w.is_empty() { "Nobody has".into() } else { format!("{w} hasn't") }),
        },
    }
}

// ---- A server of your own ---------------------------------------------------------------------------

#[derive(Default)]
struct Hosting {
    host: Option<friends::server::Host>,
    trouble: String,
    /// When it couldn't start: tried again after a while.
    tried: Option<Instant>,
}
static HOSTING: Mutex<Hosting> = Mutex::new(Hosting { host: None, trouble: String::new(), tried: None });

/// Starts or stops the server in here, as it's set.
fn hosting(dir: &Path, on: bool) {
    let mut h = HOSTING.lock().expect("hosting");
    if !on {
        *h = Hosting::default();
    } else if h.host.is_none() && h.tried.is_none_or(|t| t.elapsed() > Duration::from_secs(20)) {
        h.tried = Some(Instant::now());
        match friends::server::Host::start(dir.join("friends-server.json"), ("0.0.0.0", friends::PORT)) {
            Ok(x) => {
                tracing::info!("friends server: listening on port {}", friends::PORT);
                (h.host, h.trouble) = (Some(x), String::new());
            }
            Err(e) => {
                tracing::warn!("friends server: port {}: {e}", friends::PORT);
                h.trouble = if e.kind() == std::io::ErrorKind::AddrInUse { "A friends server is running on this PC already, or another program has its port (7742)".into() } else { e.to_string() };
            }
        }
    }
}

fn hosting_report(on: bool) -> J {
    let h = HOSTING.lock().expect("hosting");
    json!({"on": on, "running": h.host.is_some(), "trouble": h.trouble, "connected": h.host.as_ref().map_or(0, |x| x.server.count().1),
        "address": crate::wifi::local_addr().map(|a| a.to_string()).unwrap_or_default()})
}

/// The app's Friends card.
pub fn report(dir: &Path) -> J {
    with(dir, |s| {
        let t = now();
        let groups: Vec<J> = s
            .book
            .groups
            .iter()
            .map(|g| {
                let j = s.joined.iter().find(|j| j.group == *g);
                let on = s.online(&g.key);
                let mut away: Vec<J> = s.book.met.iter().filter(|m| m.0 == g.key && !on.contains(&m.1)).map(|m| json!({"name": m.1, "seen": m.2})).collect();
                away.sort_by_key(|a| -a["seen"].as_i64().unwrap_or(0));
                json!({"key": g.key, "name": g.name, "server": g.server, "invite": g.invite(), "state": j.map_or(0, |j| j.link.state()), "trouble": j.map(|j| j.link.trouble()).unwrap_or_default(), "online": on, "away": away})
            })
            .collect();
        let group = |k: &str| s.book.groups.iter().find(|g| g.key == k).map_or("", |g| g.name.as_str()).to_owned();
        let places: Vec<J> = s.places.iter().rev().map(|p| json!({"n": p.n, "own": p.own, "plan": p.place.stops.iter().map(|x| x.0.clone()).collect::<Vec<_>>(), "group": group(&p.group), "what": p.place.what, "where": near(&p.place), "system": p.place.system, "from": p.place.from, "to": p.place.to, "left": left(p.place.until), "until": p.place.until})).collect();
        json!({"name": s.book.name, "say": s.book.say, "host": hosting_report(s.book.host), "groups": groups, "places": places, "waiting": s.waiting.is_some(), "now": t,
            "said": s.said.iter().rev().map(|m| json!({"at": m.0, "group": m.1, "from": m.2, "text": m.3})).collect::<Vec<_>>()})
    })
}

/// The app's buttons. Err: what to tell the person.
pub fn command(dir: &Path, b: &J) -> Result<J, String> {
    let s = |k: &str| b[k].as_str().unwrap_or("").to_owned();
    let n = b["n"].as_i64().unwrap_or(0);
    let keys: Vec<String> = b["group"].as_str().filter(|g| !g.is_empty()).map(str::to_owned).into_iter().collect();
    let until = match b["hours"].as_i64() {
        Some(h) if h > 0 => now() + h.min(90 * 24) * 3600,
        Some(-1) => now() + i64::from(friends::MAX_KEEP_S),
        _ => tonight(),
    };
    let ok = |y: bool, no: &str| if y { Ok(json!({"ok": true})) } else { Err(no.to_owned()) };
    match b["op"].as_str().unwrap_or("") {
        "name" => with(dir, |st| {
            let name = clean(&s("name"), 24);
            if name.is_empty() {
                return Err("Type the name your friends will see".into());
            }
            if st.book.name != name {
                // Your places go by the name on them.
                st.book.name = name.clone();
                for m in &mut st.book.mine {
                    m.place.from.clone_from(&name);
                }
                for p in st.places.iter_mut().filter(|p| p.own) {
                    p.place.from.clone_from(&name);
                }
                st.joined.clear();
                st.rejoin();
            }
            Ok(json!({"ok": true}))
        }),
        op @ ("create" | "join") => {
            let g = if op == "create" { Group::new(&s("name"), &s("server")).ok_or("Give the group a name and the server's address")? } else { Group::from_invite(&s("invite")).ok_or("That isn't a whole StarScreen invite: copy all of it, from SSF1 on")? };
            with(dir, |st| {
                if st.book.name.is_empty() {
                    return Err("Type the name your friends will see first".into());
                }
                if st.book.groups.iter().any(|x| x.key == g.key) {
                    return Err(format!("You're in {} already", g.name));
                }
                if st.book.groups.len() >= MOST_GROUPS {
                    return Err(format!("{MOST_GROUPS} groups is the most: leave one first"));
                }
                st.book.groups.push(g.clone());
                st.rejoin();
                Ok(json!({"ok": true, "group": g.name}))
            })
        }
        "leave" => with(dir, |st| {
            // What you shared there goes with you.
            for m in st.book.mine.iter().filter(|m| keys.contains(&m.group)) {
                if let (Some(j), Some(i)) = (st.joined.iter().find(|j| j.group.key == m.group), unhex(&m.place.id)) {
                    j.link.send(Out::Drop(i));
                }
            }
            let had = st.book.groups.len();
            st.book.groups.retain(|g| !keys.contains(&g.key));
            let left = st.book.groups.len() != had;
            // (A moment for that to go out before the link closes.)
            std::thread::sleep(Duration::from_millis(250));
            st.rejoin();
            ok(left, "You're not in that group")
        }),
        "host" => {
            let on = b["on"].as_bool().unwrap_or(false);
            with(dir, |st| (st.book.host, st.dirty) = (on, true));
            HOSTING.lock().expect("hosting").tried = None;
            hosting(dir, on);
            Ok(json!({"ok": true}))
        }
        "say_aloud" => with(dir, |st| {
            st.book.say = b["on"].as_bool().unwrap_or(true);
            st.dirty = true;
            Ok(json!({"ok": true}))
        }),
        "say" => ok(say(dir, &s("text"), &s("to"), &keys), "Nobody's there to hear it: the group isn't connected"),
        "share" => {
            // A key from the app's own lists, or a name as it was typed.
            let (key, name) = match s("key") {
                k if !k.is_empty() => (k, String::new()),
                _ => crate::navigator::place_said(&s("place")).ok_or_else(|| format!("StarMap has no place called {}", clean(&s("place"), 40)))?,
            };
            share_key(dir, &key, &s("what"), &s("to"), until, &keys).map(|()| json!({"ok": true, "name": name}))
        }
        "share_plan" => share_plan(dir, &s("to"), until, &keys).map(|n| json!({"ok": true, "msg": format!("Shared tonight's plan: {}", stops_words(n))})),
        "share_here" => ok(share_here(dir, &s("what"), &s("to"), until, &keys), "Join a group first"),
        "remove" => ok(remove(dir, n), "That place is gone already"),
        "lead" => ok(lead(n), "Navigation can't find that place"),
        "tonight" => to_tonight(dir, n).map(|m| json!({"ok": true, "msg": m})).ok_or_else(|| "Navigation can't find that place".into()),
        _ => Err("?".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// (There's one state at a time: the tests that use it take turns.)
    static TURN: Mutex<()> = Mutex::new(());

    fn wait(what: &str, mut f: impl FnMut() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(6), "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// One friend's StarScreen: the state on its own, as `with` keeps only one.
    fn person(name: &str, g: &Group) -> State {
        let mut s = State { book: Book { name: name.into(), groups: vec![g.clone()], ..Default::default() }, ..Default::default() };
        s.rejoin();
        s
    }
    fn hear(s: &mut State) {
        let got: Vec<_> = s.joined.iter().flat_map(|j| j.link.inbox.try_iter().map(|i| (j.group.key.clone(), j.group.name.clone(), i)).collect::<Vec<_>>()).collect();
        for (k, n, i) in got {
            s.take(&k, &n, i);
        }
    }

    #[test]
    fn sharing_a_place() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let g = Group::new("Red Wing", &format!("ws://{}", l.local_addr().unwrap())).unwrap();
        let server = friends::server::Server::new(None, Default::default());
        std::thread::spawn(move || server.run(l));
        let (mut jade, mut vexa, mut mags) = (person("Jade", &g), person("Vexa", &g), person("Mags", &g));
        for p in [&jade, &vexa, &mags] {
            wait("online", || p.joined[0].link.state() == ONLINE);
        }
        let place = Place { what: "Good mining".into(), name: "Shubin SAL-2".into(), body: "Lyria".into(), system: "Stanton".into(), until: now() + 7200, ..Default::default() };
        jade.share(&[], &place);
        jade.share(&[], &Place { to: "Vexa".into(), what: "For you".into(), ..place });
        wait("both", || {
            hear(&mut vexa);
            vexa.places.len() == 2
        });
        assert_eq!(vexa.aloud[0], "Jade shared a place: Good mining, Shubin SAL-2, Lyria.");
        std::thread::sleep(Duration::from_millis(200));
        hear(&mut mags);
        assert_eq!(mags.places.iter().map(|p| p.place.what.as_str()).collect::<Vec<_>>(), ["Good mining"], "the other was meant for Vexa");
        // One who comes later gets it too; the sender, coming back, isn't told of their own.
        let mut late = person("Kestrel", &g);
        wait("late", || {
            hear(&mut late);
            late.places.len() == 1
        });
        hear(&mut jade);
        assert!(jade.places.iter().all(|p| p.own) && jade.aloud.is_empty());
        // Somebody can't change what isn't theirs.
        let mut fake = jade.places[0].place.clone();
        (fake.from, fake.what) = ("Mags".into(), "Danger".into());
        send_place(&mags.joined[0], &fake);
        std::thread::sleep(Duration::from_millis(200));
        hear(&mut vexa);
        assert!(vexa.places.iter().all(|p| p.place.what != "Danger"));
        // Taken back.
        let i = unhex(&jade.places[0].place.id).unwrap();
        jade.joined[0].link.send(Out::Drop(i));
        wait("gone", || {
            hear(&mut vexa);
            vexa.places.len() == 1
        });
        // Messages.
        jade.joined[0].link.send(Out::Live(json!({"t": "say", "at": now(), "from": "Jade", "to": "", "text": "On my way"})));
        wait("said", || {
            hear(&mut vexa);
            !vexa.said.is_empty()
        });
        assert_eq!(vexa.note.1, "Jade: On my way");
        assert_eq!(vexa.online(&g.key), ["Jade"]);
    }

    #[test]
    fn what_comes_in_isnt_trusted() {
        let ok = json!({"t": "place", "place": {"from": "V|exa\n", "what": "x".repeat(200), "name": "Lyria", "poi": -5, "pos": [400.0, 0.0, 0.0]}});
        let p = read_place(&ok).unwrap();
        assert_eq!((p.from.as_str(), p.what.len(), p.poi, p.pos), ("V exa", 40, 0, None));
        assert_eq!(read_place(&json!({"t": "place", "place": {"from": "V"}})), None);
        assert_eq!(read_place(&json!({"t": "place", "place": 5})), None);
        let mut s = State::default();
        s.take("k", "g", In::Live(json!({"t": "say", "at": now() - 1000, "from": "V", "text": "old"})));
        assert!(s.said.is_empty());
    }

    #[test]
    fn nothing_of_the_game_goes_out() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        // Everything that's ever sent, by its names: a new one has to be thought about here.
        let p = serde_json::to_value(Place { stops: vec![Default::default()], ..Default::default() }).unwrap();
        let mut k: Vec<&str> = p.as_object().unwrap().keys().map(String::as_str).collect();
        k.sort_unstable();
        assert_eq!(k, ["body", "from", "id", "name", "poi", "pos", "stops", "system", "to", "until", "what"]);
        // Where a ship was left comes from telemetry.
        DATA.lock().unwrap().ships = vec![Poi { id: -3, name: "Zeus".into(), ..Default::default() }];
        let dir = std::env::temp_dir().join(format!("friends-none-{}", std::process::id()));
        assert!(share_key(&dir, "poi:-3", "", "", now() + 60, &[]).unwrap_err().contains("Only places on StarMap"));
        DATA.lock().unwrap().ships.clear();
    }

    #[test]
    fn what_was_said() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("friends-said-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        // (Port 9: nobody answers there, and nothing goes anywhere.)
        let g = Group::new("Red Wing", "127.0.0.1:9").unwrap();
        let key = g.key.clone();
        with(&dir, |s| {
            s.book.name = "Jade".into();
            s.book.groups = vec![g];
            s.met(&key, "Vexa");
            s.met(&key, "Mags Prime");
        });
        let heard = |t: &str| match crate::voice::command_by_text(t, "computer") {
            Some((_, crate::voice::Cmd::Friends(a))) => Some(a),
            _ => None,
        };
        for (t, a) in [
            ("Tell Vexa I'm on my way.", Ask::Say("I'm on my way", "Vexa")),
            ("tell vexer that I need fuel", Ask::Say("I need fuel", "Vexa")),
            ("message mags prime bring the mole", Ask::Say("Bring the mole", "Mags Prime")),
            ("tell my friends we leave at nine", Ask::Say("We leave at nine", "")),
            ("let the red wing know I'm late", Ask::Say("I'm late", "Red Wing")),
            ("share this spot with my friends as good mining", Ask::Here("Good mining", "", 0)),
            ("share this spot as danger for an hour with Vexa", Ask::Here("Danger", "Vexa", 1)),
            ("share my location", Ask::Here("", "", 0)),
            ("share my destination with Red Wing for a week", Ask::Dest("Red Wing", 168)),
            ("share Shubin SAL 2 with Vexa", Ask::Place("shubin sal 2", "Vexa", 0)),
            ("share tonight's plan with my friends", Ask::Plan("")),
            ("join Vexa's plan", Ask::Join("Vexa")),
            ("take me to Vexa's place", Ask::Go("Vexa")),
            ("set a course for what vexa shared", Ask::Go("Vexa")),
            ("who's online", Ask::Online),
        ] {
            assert_eq!(heard(t), Some(a), "{t}");
        }
        for t in ["tell me about the zeus", "tell my wing i'm ready", "share the loot", "share it with nobody", "take me to my ship", "join the plan", "tell the people's radio to play hotcaller", "start tonight's plan", "take me to area 18", "let me know when we're close"] {
            assert_eq!(heard(t), None, "{t}");
        }
        // The same from a panel: what was touched, as it comes.
        assert_eq!(panel(&dir, "say_0", None), Err("Not sent: no group is connected".into()));
        assert_eq!(panel(&dir, "share_1010", None), Err("No destination set".into()));
        assert_eq!(panel(&dir, "share_0019Vexa", None).unwrap(), "Finding where you are...");
        assert_eq!(with(&dir, |s| s.waiting.as_ref().map(|w| (w.0.clone(), w.1.clone(), w.3.len()))), Some(("Meet here".into(), "Vexa".into(), 1)));
        assert_eq!(panel(&dir, "share_0009Nobody", None), Err("That friend isn't in your groups".into()));
        assert_eq!(panel(&dir, "share_0004", None), Err("You've left that group".into()));
        for bad in ["share_", "share_9", "share_abcd", "say_77", "say_-1", "go_x", "plan_5", "off_5", "?", ""] {
            assert!(panel(&dir, bad, None).is_err(), "{bad}");
        }
        LOCATE.store(false, Ordering::Relaxed);
        let _ = std::fs::remove_file(dir.join("friends.json"));
    }

    #[test]
    fn a_plan_and_the_panels() {
        // The longest plan still fits in what the server takes.
        let long = "\u{42f}".repeat(20);
        let p = Place { id: "0".repeat(32), from: "\u{42f}".repeat(24), what: "Tonight's plan".into(), name: "15 stops".into(), stops: vec![(long.clone(), "Magnus Gateway".into(), 12345); MOST_STOPS], ..Default::default() };
        let n = json!({"t": "place", "place": p}).to_string().len();
        assert!(n + 60 < friends::MAX_SEALED, "{n}");
        let l = line(&Shared { n: 123, group: String::new(), own: false, place: Place { until: now() + 86400 * 89, ..p.clone() } });
        assert!(l.len() <= 63 && l.starts_with("123|2|A plan for tonight|"), "{l}");
        let l = line(&Shared { n: 7, group: String::new(), own: true, place: Place { from: "Jade".into(), what: "Good|mining".into(), name: "Shubin Mining Facility SAL-2".into(), until: now() + 7300, ..Default::default() } });
        assert_eq!(l, "7|1|Good/mining|Shubin Mining Facility SAL-2|Jade|2 h");
        // A stranger's plan isn't taken on trust either.
        let mut v = serde_json::to_value(&p).unwrap();
        v["stops"] = json!((0..40).map(|i| json!([if i == 0 { String::new() } else { "x".repeat(300) }, "b", -4])).collect::<Vec<_>>());
        let q = read_place(&json!({"t": "place", "place": v})).unwrap();
        assert!(q.stops.len() == MOST_STOPS - 1 && q.stops[0].0.len() == 40 && q.stops[0].2 == 0);
    }

    #[test]
    fn times() {
        let t = tonight() - now();
        assert!((0..=24 * 3600).contains(&t));
        assert_eq!((left(now() + 90), left(now() + 3 * 3600 + 5), left(now() + 6 * 86400 + 5)), ("1 min left".into(), "3 h left".into(), "6 days left".into()));
    }
}
