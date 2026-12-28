//! Finds worth coming back for: a rock, a deposit, a wreck, noted with where it is. Said on the
//! spot ("log this find: Quantainium") or added in the app; the position comes from /showlocation,
//! so the Locate command is sent when there's no fresh one. Navigation leads back to them. Kept on
//! this PC (`finds.json`), LIVE and PTU apart.
//!
//! Rocks don't last: what's there now may be gone in another server or tomorrow. The place where a
//! kind of rock turns up stays good.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};

use crate::fields_gen::id;
use crate::navcore as nc;
use crate::navigator::Target;
use crate::parked::Fix;
use crate::snapshot::Snapshot;
use crate::starmap::{Data, Poi, DATA};
use crate::wire::Value;

/// Navigation knows them by numbers below this ("poi:-1000003"); ships have the ones above.
pub const BASE: i64 = 1_000_000;
/// How long a position is waited for.
const WAIT_S: u64 = 25;
const FRESH_S: i64 = 45;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Find {
    pub n: i64,
    pub ms: i64,
    /// What it is; empty when it wasn't said.
    pub name: String,
    /// "ship", "roc", "hand", "salvage" or empty.
    pub how: String,
    /// 0 to 1000; 0 not known.
    pub quality: u32,
    pub note: String,
    pub system: String,
    pub body: String,
    pub place: String,
    pub pos: Option<[f64; 3]>,
    /// The position is carried on from an older one.
    pub rough: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Book {
    next: i64,
    channels: BTreeMap<String, Vec<Find>>,
}

#[derive(Default)]
struct State {
    dir: PathBuf,
    book: Book,
    dirty: bool,
    stale: bool,
    /// Noted, its position on its way.
    waiting: Option<(Find, Instant)>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Logged in the app: name, how, quality, note.
pub static FROM_APP: Mutex<Vec<(String, String, u32, String)>> = Mutex::new(Vec::new());

impl State {
    fn list(&mut self) -> &mut Vec<Find> {
        self.book.channels.entry(crate::parked::channel()).or_default()
    }
    fn keep(&mut self, mut f: Find) -> Find {
        self.book.next += 1;
        f.n = self.book.next;
        self.list().push(f.clone());
        self.dirty = true;
        self.stale = true;
        f
    }
}

fn with<R>(dir: &Path, f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().expect("finds");
    if g.as_ref().is_none_or(|s| s.dir != dir) {
        let book = std::fs::read(dir.join("finds.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        *g = Some(State { dir: dir.to_path_buf(), book, stale: true, ..Default::default() });
    }
    let s = g.as_mut().expect("finds");
    let r = f(s);
    if std::mem::take(&mut s.dirty) {
        let tmp = s.dir.join("finds.json.new");
        if let Err(e) = serde_json::to_vec(&s.book).map_err(std::io::Error::from).and_then(|j| std::fs::write(&tmp, j)).and_then(|()| std::fs::rename(&tmp, s.dir.join("finds.json"))) {
            tracing::warn!("finds.json: {e}");
        }
    }
    r
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Notes one here. True: it's down with its position; false: Locate has to say where first.
pub fn log(dir: &Path, name: &str, how: &str, quality: u32, note: &str, snap: &Snapshot, fix: Option<&Fix>) -> bool {
    let st = |f| match snap.get(f) {
        Value::Str(v) => v.trim().to_owned(),
        _ => String::new(),
    };
    let f = Find { ms: now_ms(), name: name.trim().to_owned(), how: how.to_owned(), quality: quality.min(1000), note: note.trim().chars().take(200).collect(), system: st(id::LOC_SYSTEM), body: st(id::LOC_BODY), place: st(id::LOC_PLACE), ..Default::default() };
    with(dir, |s| match fix.filter(|x| !x.moved && x.age_s <= FRESH_S) {
        Some(x) => {
            s.keep(Find { body: x.body.clone(), pos: Some(x.pos), ..f });
            true
        }
        None => {
            s.waiting = Some((f, Instant::now()));
            false
        }
    })
}

/// Every tick: a noted find whose position has come (or isn't coming). What to say about it.
pub fn tick(dir: &Path, fix: Option<&Fix>) -> Option<String> {
    let said = with(dir, |s| {
        let (f, at) = s.waiting.as_ref()?;
        let since = at.elapsed().as_secs();
        let fresh = fix.filter(|x| !x.moved && x.age_s <= since as i64 + 2);
        if fresh.is_none() && since < WAIT_S {
            return None;
        }
        let f = f.clone();
        s.waiting = None;
        // Late: the position carried on from an older one is better than none.
        let x = fresh.or(fix.filter(|x| x.age_s < 600));
        let f = s.keep(match x {
            Some(x) => Find { body: x.body.clone(), pos: Some(x.pos), rough: fresh.is_none(), ..f },
            None => f,
        });
        Some(match (f.pos, f.rough) {
            (Some(_), false) => format!("Logged: {} on {}. I can lead you back to it.", label(&f), f.body),
            (Some(_), true) => format!("Logged: {} on {}, about here.", label(&f), f.body),
            _ => format!("Logged: {}, {}. I don't have a position, so I can't lead you back to the spot.", label(&f), spot(&f)),
        })
    });
    show(dir);
    said
}

pub fn forget(dir: &Path, n: i64) -> bool {
    with(dir, |s| {
        let before = s.list().len();
        s.list().retain(|x| x.n != n);
        s.dirty = s.list().len() != before;
        s.stale |= s.dirty;
        s.dirty
    })
}

pub fn edit(dir: &Path, n: i64, name: &str, how: &str, quality: u32, note: &str) -> bool {
    with(dir, |s| {
        let Some(f) = s.list().iter_mut().find(|x| x.n == n) else { return false };
        (f.name, f.how, f.quality, f.note) = (name.trim().to_owned(), how.to_owned(), quality.min(1000), note.trim().chars().take(200).collect());
        s.dirty = true;
        s.stale = true;
        true
    })
}

fn label(f: &Find) -> String {
    if f.name.is_empty() { "a find".into() } else { f.name.clone() }
}
fn spot(f: &Find) -> String {
    [&f.place, &f.body].into_iter().find(|x| !x.is_empty()).cloned().unwrap_or_else(|| if f.system.is_empty() { "somewhere".into() } else { format!("{}, in space", f.system) })
}

fn poi(f: &Find, d: &Data) -> Option<Poi> {
    let c = d.container(&f.body)?;
    let [lat, lon, h] = f.pos?;
    let km = nc::local_km(lat, lon, (c.body.radius_m + h) / 1000.0);
    Some(Poi { id: -(BASE + f.n), name: if f.name.is_empty() { "Your find".into() } else { f.name.clone() }, kind: if f.rough { "Your find, about here".into() } else { "Your find".into() }, qt_marker: -1, system: c.body.system.clone(), planet: c.body.name.clone(), lat, lon, height_m: h, local_km: km, ..Default::default() })
}

fn show(dir: &Path) {
    let Some(list) = with(dir, |s| {
        let due = std::mem::take(&mut s.stale);
        (due || crate::starmap::FINDS_DUE.swap(false, std::sync::atomic::Ordering::Relaxed)).then(|| s.list().clone())
    }) else { return };
    let mut d = DATA.lock().expect("starmap");
    let v: Vec<Poi> = list.iter().filter_map(|f| poi(f, &d)).collect();
    d.finds = v;
}

/// The other channel's finds aren't these.
pub fn channel_changed(dir: &Path) {
    with(dir, |s| s.stale = true);
}

/// What Navigation should lead to for one: its spot, else the planet or moon it's on.
pub fn target(n: i64, d: &Data) -> Option<Target> {
    if d.poi(-(BASE + n)).is_some() {
        return Some(Target::Poi(-(BASE + n)));
    }
    let mut g = STATE.lock().expect("finds");
    let f = g.as_mut()?.list().iter().find(|x| x.n == n)?.clone();
    d.container(&f.body).map(|c| Target::Body(c.id))
}

/// For the panels' list, the newest first: number, name, where.
pub fn rows() -> Vec<(i64, String, String)> {
    let mut g = STATE.lock().expect("finds");
    let Some(s) = g.as_mut() else { return Vec::new() };
    s.list().iter().rev().map(|f| (f.n, if f.quality > 0 { format!("{} {}", label(f), f.quality) } else { label(f) }, spot(f))).collect()
}

pub fn report(dir: &Path) -> J {
    let list = with(dir, |s| s.list().clone());
    let waiting = with(dir, |s| s.waiting.is_some());
    let d = DATA.lock().expect("starmap");
    let view = crate::navigator::VIEW.lock().expect("nav view").clone();
    let mut v: Vec<(Option<f64>, J)> = list
        .iter()
        .rev()
        .map(|f| {
            let away = d.poi(-(BASE + f.n)).filter(|p| p.system.eq_ignore_ascii_case(&view.system)).and_then(|p| Some(nc::dist(view.pos?, nc::to_system_m(&d.container(&p.planet)?.body, p.local_km, view.at))));
            (away, json!({"n": f.n, "ms": f.ms, "name": f.name, "how": f.how, "quality": f.quality, "note": f.note, "where": spot(f), "system": f.system, "rough": f.rough, "exact": f.pos.is_some(),
                "guide": d.poi(-(BASE + f.n)).is_some() || d.container(&f.body).is_some(), "dist": away.map(nc::fmt_dist), "key": Target::Poi(-(BASE + f.n)).key(), "dest": view.dest_key == Target::Poi(-(BASE + f.n)).key()}))
        })
        .collect();
    // The nearest first, then the newest.
    v.sort_by(|a, b| match (a.0, b.0) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        (a, b) => b.is_some().cmp(&a.is_some()),
    });
    json!({"finds": v.into_iter().map(|x| x.1).collect::<Vec<_>>(), "waiting": waiting, "names": names()})
}

/// Everything that can be mined, by name.
fn names() -> Vec<String> {
    let mut v: Vec<String> = crate::mining::DATA.read().expect("mining").wiki.minerals.iter().map(|m| m.name.clone()).collect();
    v.sort();
    v.dedup();
    v
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    /// Note one here: what it is, and its quality (0 not said).
    Log(&'static str, u32),
    /// Where they are, or those of a kind.
    Where(&'static str),
    Go(&'static str),
}

/// What a spoken name means: the mineral it's closest to, else the words themselves.
fn named(w: &str) -> String {
    let w = w.trim().trim_start_matches("some ").trim_start_matches("a ").trim_start_matches("an ").trim();
    // (Everybody says quantanium; the game writes Quantainium.)
    let w = w.replace("quantanium", "quantainium");
    let all: Vec<(i64, String, String)> = names().into_iter().map(|n| (0, n, String::new())).collect();
    crate::uexask::commodity_in(&all, &w).unwrap_or_else(|| {
        let mut c = w.chars();
        c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
    })
}

/// "Log this find", "log a find of Quantainium, quality 720", "take me to my last find".
pub fn ask(t: &str) -> Option<Ask> {
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let lead = |l: &[&str]| l.iter().find_map(|p| if t == p.trim_end() { Some("") } else { t.strip_prefix(p) }).map(str::trim);
    if let Some(r) = lead(&["log this find ", "log a find ", "log find ", "log my find ", "mark this find ", "save this find ", "log this rock ", "log this deposit ", "log this spot ", "log this wreck ", "mark this rock ", "mark this deposit ", "remember this rock ", "remember this spot ", "remember this deposit "]) {
        let r = r.trim_start_matches("as ").trim_start_matches("of ").trim_start_matches("for ");
        let (what, q) = r.rsplit_once("quality").map_or((r, 0), |(a, n)| (a.trim(), crate::voicecat::spoken_number(n.trim_start_matches(" of ")).map_or(0, |n| n.clamp(0.0, 1000.0) as u32)));
        return Some(Ask::Log(if what.is_empty() { "" } else { leak(named(what)) }, q));
    }
    if ["where are my finds", "what finds do i have", "list my finds", "what have i logged", "where was my last find", "where's my last find"].contains(&t) {
        return Some(Ask::Where(""));
    }
    if let Some(r) = lead(&["take me to my ", "take me back to my ", "guide me to my ", "guide me back to my ", "lead me to my ", "navigate to my ", "set a course to my ", "set a course for my "]) {
        if matches!(r, "last find" | "find" | "latest find" | "nearest find" | "closest find") {
            return Some(Ask::Go(""));
        }
        return r.strip_suffix(" find").map(|w| Ask::Go(leak(named(w))));
    }
    // "Where did I find Hadanite": only when there is one; the question can be about loot.
    let w = lead(&["where did i find ", "where did we find ", "where did i log "]).filter(|w| !w.is_empty())?;
    let n = named(w);
    let mut g = STATE.lock().expect("finds");
    g.as_mut()?.list().iter().any(|f| f.name.eq_ignore_ascii_case(&n)).then(|| Ask::Where(leak(n)))
}

/// The answer; for a new one without a fresh position, `locate` asks the game for it.
pub fn answer(dir: &Path, a: Ask, snap: &Snapshot, fix: Option<&Fix>, locate: impl FnOnce()) -> String {
    let of = |w: &str| with(dir, |s| s.list().iter().rev().filter(|f| w.is_empty() || f.name.eq_ignore_ascii_case(w)).cloned().collect::<Vec<_>>());
    match a {
        Ask::Log(name, q) => {
            if log(dir, name, "", q, "", snap, fix) {
                show(dir);
                let f = of("").remove(0);
                format!("Logged: {} on {}. I can lead you back to it.", label(&f), f.body)
            } else {
                locate();
                "Noting it. Checking where we are.".into()
            }
        }
        Ask::Where(w) => {
            let v = of(w);
            if v.is_empty() {
                return "You haven't logged any finds. On the spot, say log this find, and what it is.".into();
            }
            let l: Vec<String> = v.iter().take(3).map(|f| format!("{}, {}", label(f), spot(f))).collect();
            format!("{}.{}", l.join("; "), if v.len() > 3 { format!(" And {} more, in the app's Resources.", v.len() - 3) } else { String::new() })
        }
        Ask::Go(w) => {
            let Some(f) = of(w).into_iter().next() else { return if w.is_empty() { "You haven't logged any finds yet.".into() } else { format!("I don't have a {w} find.") } };
            let d = DATA.lock().expect("starmap");
            match target(f.n, &d) {
                Some(t) => {
                    crate::navigator::APP_CMDS.lock().expect("nav cmds").push(crate::navigator::Cmd::Set(t));
                    format!("Navigation is set to {}, {}.", if w.is_empty() { "your last find".into() } else { format!("your {}", label(&f)) }, spot(&f))
                }
                None => format!("That one's {}, but I don't have a position for it.", spot(&f)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noted_with_or_without_a_position() {
        let dir = std::env::temp_dir().join(format!("ss-finds-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let snap = Snapshot::empty();
        let at = |age_s, moved| Fix { body: "Daymar".into(), pos: [10.0, 20.0, 5.0], age_s, moved };
        assert!(log(&dir, "Hadanite", "hand", 720, "", &snap, Some(&at(5, false))));
        // Walked on since: a new position is asked for, and taken when it comes.
        assert!(!log(&dir, "Gold", "", 0, "", &snap, Some(&at(5, true))));
        assert_eq!(tick(&dir, Some(&at(30, true))), None);
        assert_eq!(tick(&dir, Some(&at(0, false))).as_deref(), Some("Logged: Gold on Daymar. I can lead you back to it."));
        assert_eq!(tick(&dir, Some(&at(0, false))), None);
        assert_eq!(rows().iter().map(|r| r.1.as_str()).collect::<Vec<_>>(), ["Gold", "Hadanite 720"]);
        assert!(edit(&dir, 1, "Hadanite", "roc", 800, "by the big rock") && forget(&dir, 2) && !forget(&dir, 2));
        assert_eq!(rows(), [(1, "Hadanite 800".into(), "Daymar".into())]);
        assert_eq!(ask("where did i find hadanite"), Some(Ask::Where("Hadanite")));
        assert_eq!(ask("where did i find my helmet"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_was_meant() {
        assert_eq!(ask("log this find"), Some(Ask::Log("", 0)));
        assert_eq!(ask("log a find of taranite quality 720"), Some(Ask::Log("Taranite", 720)));
        assert_eq!(ask("log this rock as gold"), Some(Ask::Log("Gold", 0)));
        assert_eq!(ask("take me to my last find"), Some(Ask::Go("")));
        assert_eq!(ask("take me to my gold find"), Some(Ask::Go("Gold")));
        for t in ["take me to my ship", "log out", "find my ship", "logbook"] {
            assert_eq!(ask(t), None, "{t}");
        }
    }
}
