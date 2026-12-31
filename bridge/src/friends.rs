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
    mine: Vec<Mine>,
    /// Places you don't want to see: id and when they run out anyway.
    hidden: Vec<(String, i64)>,
    /// Friends met, by group key: name and when last heard (unix seconds).
    met: Vec<(String, String, i64)>,
}

impl Default for Book {
    fn default() -> Book {
        Book { name: String::new(), groups: Vec::new(), say: true, mine: Vec::new(), hidden: Vec::new(), met: Vec::new() }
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
    ping: (i32, String),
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
                let line = format!("{} shared a place: {}, {}.", p.from, p.what, near(&p));
                if self.put(key, false, p) && self.book.say {
                    self.aloud.push(line);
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
                        self.ping = (self.ping.0.wrapping_add(1), format!("{from}: {text}"));
                        if self.book.say {
                            self.aloud.push(format!("{from} says: {text}."));
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn online(&self, group: &str) -> Vec<String> {
        let t = now();
        let mut v: Vec<String> = self.book.met.iter().filter(|m| m.0 == group && t - m.2 <= GONE_S as i64).map(|m| m.1.clone()).collect();
        v.sort_by_key(|n| n.to_lowercase());
        v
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
    let aloud = with(dir, |s| {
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
                s.aloud.push("Shared this spot.".into());
            } else if since > WAIT_S {
                s.waiting = None;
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
    // By number when it's the same place in this StarMap, else by its name.
    let same = |x: &&Poi| x.name.eq_ignore_ascii_case(&p.name) && (p.system.is_empty() || x.system.eq_ignore_ascii_case(&p.system));
    if let Some(x) = d.poi(p.poi).filter(same).or_else(|| d.pois.iter().find(same)) {
        return Some(Target::Poi(x.id));
    }
    let c = d.container(&p.name).or_else(|| d.container(&p.body))?;
    Some(Target::Body(c.id))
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
    snap.put(id::PING_SEQ, Value::I32(s.ping.0));
    snap.put(id::PING_FROM, Value::Str(truncate_utf8(&s.ping.1, 63).to_owned()));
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
    with(dir, |s| {
        let Some(i) = s.places.iter().position(|p| p.n == n) else { return false };
        let p = s.places.remove(i);
        if p.own {
            s.book.mine.retain(|m| m.place.id != p.place.id);
            if let (Some(j), Some(i)) = (s.joined.iter().find(|j| j.group.key == p.group), unhex(&p.place.id)) {
                j.link.send(Out::Drop(i));
            }
        } else {
            s.book.hidden.push((p.place.id, p.place.until));
        }
        s.dirty = true;
        s.stale = true;
        true
    })
}

/// Puts a shared place on tonight's plan. What became of it, in words.
pub fn to_tonight(dir: &Path, n: i64) -> Option<String> {
    let t = target(n, &DATA.lock().expect("starmap"))?;
    let name = STATE.lock().expect("friends").as_ref()?.places.iter().find(|p| p.n == n).map(|p| p.place.name.clone())?;
    Some(crate::tonight::add_place(dir, t.key(), &name))
}

pub fn lead(n: i64) -> bool {
    let t = target(n, &DATA.lock().expect("starmap"));
    t.map(|t| crate::navigator::APP_CMDS.lock().expect("nav cmds").push(crate::navigator::Cmd::Set(t))).is_some()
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
        let places: Vec<J> = s.places.iter().rev().map(|p| json!({"n": p.n, "own": p.own, "group": group(&p.group), "what": p.place.what, "where": near(&p.place), "system": p.place.system, "from": p.place.from, "to": p.place.to, "left": left(p.place.until), "until": p.place.until})).collect();
        json!({"name": s.book.name, "say": s.book.say, "groups": groups, "places": places, "waiting": s.waiting.is_some(), "now": t,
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
        assert_eq!(vexa.ping, (1, "Jade: On my way".into()));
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
        // Everything that's ever sent, by its names: a new one has to be thought about here.
        let p = serde_json::to_value(Place::default()).unwrap();
        let mut k: Vec<&str> = p.as_object().unwrap().keys().map(String::as_str).collect();
        k.sort_unstable();
        assert_eq!(k, ["body", "from", "id", "name", "poi", "pos", "system", "to", "until", "what"]);
        // Where a ship was left comes from telemetry.
        DATA.lock().unwrap().ships = vec![Poi { id: -3, name: "Zeus".into(), ..Default::default() }];
        let dir = std::env::temp_dir().join(format!("friends-none-{}", std::process::id()));
        assert!(share_key(&dir, "poi:-3", "", "", now() + 60, &[]).unwrap_err().contains("Only places on StarMap"));
        DATA.lock().unwrap().ships.clear();
    }

    #[test]
    fn times() {
        let t = tonight() - now();
        assert!((0..=24 * 3600).contains(&t));
        assert_eq!((left(now() + 90), left(now() + 3 * 3600 + 5), left(now() + 6 * 86400 + 5)), ("1 min left".into(), "3 h left".into(), "6 days left".into()));
    }
}
