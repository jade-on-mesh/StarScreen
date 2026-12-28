//! What you carry that you didn't buy: salvage, ore, boxes off a wreck. The game tells StarScreen
//! neither what a scraper brings in nor what's in the hold, so you say it ("add 12 SCU of RMC") or
//! tap it on a panel or in the app. What the log says you sold comes off by itself. From that: what
//! it's worth, where the whole load sells best, and what each trip made. Kept on this PC
//! (`hold.json`), LIVE and PTU apart.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};

use crate::fields_gen::id;
use crate::snapshot::Snapshot;
use crate::trade::{demand_of, num, text, wants, Market};
use crate::wire::Value;

pub const RMC: &str = "Recycled Material Composite";
pub const CM: &str = "Construction Materials";
pub const SCRAP: &str = "Scrap";
/// Always on the panels, to tap up and down.
const USUAL: [&str; 3] = [RMC, CM, SCRAP];
const ROWS: usize = 8;
const KEEP: usize = 300;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub scu: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sale {
    pub ms: i64,
    pub name: String,
    pub scu: f64,
    pub total: f64,
    pub place: String,
}

/// From the first thing taken aboard until the hold is empty again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trip {
    pub from: i64,
    pub to: i64,
    /// Seconds of it in the game.
    pub secs: f64,
    pub items: Vec<Item>,
    pub sold: Vec<Sale>,
}

impl Trip {
    fn made(&self) -> f64 {
        self.sold.iter().map(|s| s.total).sum()
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Chan {
    now: Trip,
    done: Vec<Trip>,
}

#[derive(Default)]
struct State {
    dir: PathBuf,
    book: BTreeMap<String, Chan>,
    dirty: bool,
    seen_ms: i64,
    saved_ms: i64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(dir: &Path, f: impl FnOnce(&mut Chan, &mut bool) -> R) -> R {
    let mut g = STATE.lock().expect("hold");
    if g.as_ref().is_none_or(|s| s.dir != dir) {
        let book = std::fs::read(dir.join("hold.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        *g = Some(State { dir: dir.to_path_buf(), book, ..Default::default() });
    }
    let s = g.as_mut().expect("hold");
    let r = f(s.book.entry(crate::parked::channel()).or_default(), &mut s.dirty);
    if std::mem::take(&mut s.dirty) {
        save(s);
    }
    r
}

fn save(s: &State) {
    let tmp = s.dir.join("hold.json.new");
    if let Err(e) = serde_json::to_vec(&s.book).map_err(std::io::Error::from).and_then(|j| std::fs::write(&tmp, j)).and_then(|()| std::fs::rename(&tmp, s.dir.join("hold.json"))) {
        tracing::warn!("hold.json: {e}");
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
fn round(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn close(c: &mut Chan, ms: i64) {
    c.now.items.retain(|i| i.scu >= 0.005);
    if c.now.items.is_empty() {
        let mut t = std::mem::take(&mut c.now);
        if !t.sold.is_empty() {
            t.to = ms;
            c.done.push(t);
            let n = c.done.len();
            if n > KEEP {
                c.done.drain(..n - KEEP);
            }
        }
    }
}

/// Puts so much more of something in the hold (or takes it out): what there is of it now.
pub fn add(dir: &Path, name: &str, scu: f64) -> f64 {
    let have = with(dir, |c, _| c.now.items.iter().find(|i| i.name == name).map_or(0.0, |i| i.scu));
    set(dir, name, have + scu)
}

pub fn set(dir: &Path, name: &str, scu: f64) -> f64 {
    let scu = round(scu.clamp(0.0, 100_000.0));
    let name = name.trim();
    if name.is_empty() {
        return 0.0;
    }
    with(dir, |c, dirty| {
        *dirty = true;
        if c.now.items.is_empty() && c.now.sold.is_empty() && scu > 0.0 {
            c.now = Trip { from: now_ms(), ..Default::default() };
        }
        match c.now.items.iter_mut().find(|i| i.name == name) {
            Some(i) => i.scu = scu,
            None if scu > 0.0 => c.now.items.push(Item { name: name.to_owned(), scu }),
            None => {}
        }
        close(c, now_ms());
        scu
    })
}

/// It's gone, sold or not.
pub fn empty(dir: &Path) {
    with(dir, |c, dirty| {
        *dirty = true;
        c.now.items.clear();
        close(c, now_ms());
    });
}

/// A sale from the game's log: what it took of the hold. (Bought goods sold aren't in here.)
pub fn sold(dir: &Path, d: &crate::tradelog::Deal) {
    if !d.sell || d.total <= 0.0 {
        return;
    }
    // The log doesn't always say how much: then what the money would buy of it.
    let scu = if d.scu > 0.0 { d.scu } else { crate::trade::price_here(d.term, &d.name, true).filter(|p| *p > 0.0).map_or(0.0, |p| d.total / p) };
    with(dir, |c, dirty| {
        let Some(i) = c.now.items.iter_mut().find(|i| i.name.eq_ignore_ascii_case(&d.name)) else { return };
        let gone = if scu > 0.0 { scu.min(i.scu) } else { i.scu };
        // (What was left within one box is the box.)
        i.scu = if i.scu - gone < 0.5 { 0.0 } else { round(i.scu - gone) };
        c.now.sold.push(Sale { ms: d.ms, name: i.name.clone(), scu: round(gone), total: d.total, place: d.place.clone() });
        close(c, d.ms);
        *dirty = true;
    });
}

/// The terminal turned a sale down after all: back in the hold.
pub fn unsold(dir: &Path, d: &crate::tradelog::Deal) {
    with(dir, |c, dirty| {
        let same = |s: &Sale| s.ms == d.ms && s.name.eq_ignore_ascii_case(&d.name);
        if !c.now.sold.iter().any(same) && c.now.items.is_empty() && c.done.last().is_some_and(|t| t.sold.iter().any(same)) {
            c.now = c.done.pop().unwrap_or_default();
        }
        let Some(k) = c.now.sold.iter().position(same) else { return };
        let s = c.now.sold.remove(k);
        match c.now.items.iter_mut().find(|i| i.name == s.name) {
            Some(i) => i.scu = round(i.scu + s.scu),
            None => c.now.items.push(Item { name: s.name, scu: s.scu }),
        }
        *dirty = true;
    });
}

/// Called while you're in the game: how long the trip has taken.
pub fn tick(dir: &Path, ms: i64) {
    let mut g = STATE.lock().expect("hold");
    let Some(s) = g.as_mut().filter(|s| s.dir == dir) else { return };
    let dt = ms - std::mem::replace(&mut s.seen_ms, ms);
    if !(1..10_000).contains(&dt) {
        return;
    }
    if let Some(c) = s.book.get_mut(&crate::parked::channel()).filter(|c| !c.now.items.is_empty()) {
        c.now.secs += dt as f64 / 1000.0;
        if ms - s.saved_ms > 60_000 {
            s.saved_ms = ms;
            save(s);
        }
    }
}

// ---- Where it sells ----

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Load {
    pub name: String,
    pub scu: f64,
    pub price: f64,
    /// Nobody has reported how much of it they want.
    pub unsure: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Stop {
    pub term: i64,
    pub name: String,
    pub system: String,
    pub loads: Vec<Load>,
    pub total: f64,
    /// It takes everything.
    pub all: bool,
}

/// Every terminal in those systems (none: anywhere) that takes any of it, what pays most first.
pub fn stops(m: &Market, items: &[Item], systems: &[String]) -> Vec<Stop> {
    let mut by: BTreeMap<i64, Stop> = BTreeMap::new();
    for p in m.prices.iter().filter(|p| num(p, "price_sell") > 0.0 && wants(p)) {
        let Some(i) = items.iter().find(|i| i.name.eq_ignore_ascii_case(text(p, "commodity_name"))) else { continue };
        let term = num(p, "id_terminal") as i64;
        let want = demand_of(p);
        let scu = if want > 0.0 { i.scu.min(want) } else { i.scu };
        let s = by.entry(term).or_insert_with(|| Stop { term, ..Default::default() });
        s.total += scu * num(p, "price_sell");
        s.loads.push(Load { name: i.name.clone(), scu, price: num(p, "price_sell"), unsure: want <= 0.0 });
    }
    let mut v: Vec<Stop> = by
        .into_values()
        .filter_map(|mut s| {
            let t = m.terminal(s.term)?;
            s.system = text(t, "star_system_name").to_owned();
            if !systems.is_empty() && !systems.iter().any(|x| x.eq_ignore_ascii_case(&s.system)) {
                return None;
            }
            s.name = m.name_of(s.term);
            s.all = s.loads.len() == items.len() && s.loads.iter().all(|l| items.iter().any(|i| i.name == l.name && l.scu >= i.scu - 0.005));
            Some(s)
        })
        .collect();
    v.sort_by(|a, b| b.total.total_cmp(&a.total).then(b.all.cmp(&a.all)));
    v
}

/// Each thing where it pays most, over as many stops as that takes.
pub fn split(all: &[Stop], items: &[Item]) -> Vec<Stop> {
    let mut out: Vec<Stop> = Vec::new();
    for i in items {
        let mut left = i.scu;
        let mut at: Vec<(&Stop, &Load)> = all.iter().flat_map(|s| s.loads.iter().filter(|l| l.name == i.name).map(move |l| (s, l))).collect();
        // The same price at a stop that's on the way anyway comes first.
        at.sort_by(|a, b| b.1.price.total_cmp(&a.1.price).then_with(|| out.iter().any(|o| o.term == b.0.term).cmp(&out.iter().any(|o| o.term == a.0.term))));
        for (s, l) in at {
            if left < 0.005 {
                break;
            }
            let scu = left.min(l.scu);
            left -= scu;
            let k = out.iter().position(|o| o.term == s.term).unwrap_or_else(|| {
                out.push(Stop { term: s.term, name: s.name.clone(), system: s.system.clone(), ..Default::default() });
                out.len() - 1
            });
            out[k].total += scu * l.price;
            out[k].loads.push(Load { scu, ..l.clone() });
        }
    }
    out.sort_by(|a, b| b.total.total_cmp(&a.total));
    out
}

struct Plan {
    /// What each thing fetches at its best price there.
    worth: Vec<f64>,
    best: Vec<Stop>,
    split: Vec<Stop>,
}

fn plan(items: &[Item], systems: &[String]) -> Option<Plan> {
    crate::trade::market(|m| {
        let best = stops(m, items, systems);
        let worth = items.iter().map(|i| best.iter().flat_map(|s| &s.loads).filter(|l| l.name == i.name).map(|l| l.price).fold(0.0, f64::max) * i.scu).collect();
        let split = split(&best, items);
        Plan { worth, best, split }
    })
}

fn total(s: &[Stop]) -> f64 {
    s.iter().map(|x| x.total).sum()
}

/// Sets Navigation to a terminal: its name when StarMap has it.
pub fn go(term: i64) -> Option<String> {
    let (t, name) = crate::trade::market(|m| m.terminal(term).cloned().map(|t| (t, m.name_of(term)))).flatten()?;
    let (key, _) = crate::tradeplan::place_of(&t)?;
    crate::navigator::APP_CMDS.lock().expect("nav cmds").push(crate::navigator::Cmd::Set(crate::navigator::Target::parse(&key)?));
    Some(name)
}

/// The panel's button: to where the load sells best.
pub fn go_best(dir: &Path) -> Option<String> {
    let system = SYSTEM.lock().expect("hold system").clone();
    let items = with(dir, |c, _| c.now.items.clone());
    go(plan(&items, &[system])?.best.first()?.term)
}

/// The panel's rows: the three from salvage, then whatever else is aboard.
fn shown(items: &[Item]) -> Vec<Item> {
    let mut v: Vec<Item> = USUAL.iter().map(|n| items.iter().find(|i| i.name == *n).cloned().unwrap_or(Item { name: (*n).into(), scu: 0.0 })).collect();
    v.extend(items.iter().filter(|i| !USUAL.contains(&i.name.as_str())).cloned());
    v
}

/// One SCU more or less of a panel's row.
pub fn nudge(dir: &Path, row: usize, by: f64) {
    let items = with(dir, |c, _| c.now.items.clone());
    if let Some(i) = shown(&items).get(row) {
        add(dir, &i.name, by);
    }
}

/// What's aboard, by name and SCU.
pub fn aboard(dir: &Path) -> Vec<(String, f32)> {
    with(dir, |c, _| c.now.items.iter().map(|i| (i.name.clone(), i.scu as f32)).collect())
}

fn scu(n: f64) -> String {
    if (n - n.round()).abs() < 0.005 { format!("{n:.0}") } else { format!("{n:.2}").trim_end_matches('0').to_owned() }
}
fn aeuc(n: f64) -> String {
    crate::logbook::group(n.round() as i64)
}

type Seen = (String, Option<std::time::Instant>, Vec<(u16, Value)>);
/// The system the panels' figures are for.
static SYSTEM: Mutex<String> = Mutex::new(String::new());
static OUT: Mutex<Option<Seen>> = Mutex::new(None);

pub fn publish(dir: &Path, snap: &mut Snapshot) {
    let items = with(dir, |c, _| c.now.items.clone());
    let system = crate::tradeplan::system_now(snap);
    let key = format!("{system}{items:?}");
    let mut g = OUT.lock().expect("hold out");
    let o = g.get_or_insert_with(Default::default);
    // The market is big: only when something changed, or now and then for the prices.
    if o.0 != key || o.1.is_none_or(|t| t.elapsed().as_secs() >= 30) {
        let p = plan(&items, std::slice::from_ref(&system));
        let fit = |s: &str, n: usize| crate::trade::fit_name(s, n).replace('|', "/");
        let txt = |s: String| Value::Str(crate::wire::truncate_utf8(&s, 63).to_owned());
        let rows = shown(&items);
        let mut v = Vec::new();
        for i in 0..ROWS {
            v.push((id::HOLD_0 + i as u16, rows.get(i).map_or(Value::Absent, |r| {
                let w = items.iter().position(|x| x.name == r.name).and_then(|k| p.as_ref().map(|p| p.worth[k])).unwrap_or(0.0);
                txt(format!("{}|{}|{w:.0}", fit(&r.name, 28), scu(r.scu)))
            })));
        }
        let sum: f64 = items.iter().map(|i| i.scu).sum();
        v.push((id::HOLD_SUM, txt(format!("{}|{:.0}", scu(sum), p.as_ref().map_or(0.0, |p| p.worth.iter().sum())))));
        let best = p.as_ref().and_then(|p| p.best.first());
        v.push((id::HOLD_SELL, best.map_or(Value::Absent, |s| txt(format!("{}|{:.0}|{}", fit(&s.name, 30), s.total, u8::from(s.all))))));
        let sp = p.as_ref().filter(|p| p.split.len() > 1 && total(&p.split) > best.map_or(0.0, |b| b.total) * 1.03);
        v.push((id::HOLD_SPLIT, sp.map_or(Value::Absent, |p| txt(format!("{}|{:.0}|{}", p.split.len(), total(&p.split), p.split.iter().map(|s| fit(&s.name, 14)).collect::<Vec<_>>().join(", "))))));
        *SYSTEM.lock().expect("hold system") = system;
        *o = (key, Some(std::time::Instant::now()), v);
    }
    for (f, v) in &o.2 {
        snap.put(*f, v.clone());
    }
}

/// For the app.
pub fn report(dir: &Path, systems: &[String]) -> J {
    let (now, done) = with(dir, |c, _| (c.now.clone(), c.done.clone()));
    let p = plan(&now.items, systems);
    let day = |t: &Trip, d: i64| now_ms() - t.to < d * 86_400_000;
    let sum = |f: &dyn Fn(&Trip) -> bool| {
        let (n, made, secs) = done.iter().filter(|t| f(t)).fold((0, 0.0, 0.0), |a, t| (a.0 + 1, a.1 + t.made(), a.2 + t.secs));
        json!({"n": n, "made": made, "hourly": if secs >= 60.0 { made * 3600.0 / secs } else { 0.0 }})
    };
    json!({
        "market": p.is_some(),
        "trip": now,
        "made": now.made(),
        "rows": shown(&now.items),
        "worth": p.as_ref().map(|p| shown(&now.items).iter().map(|r| now.items.iter().position(|x| x.name == r.name).map_or(0.0, |k| p.worth[k])).collect::<Vec<_>>()),
        "best": p.as_ref().map(|p| p.best.iter().take(6).collect::<Vec<_>>()),
        "split": p.as_ref().filter(|p| p.split.len() > 1 && total(&p.split) > p.best.first().map_or(0.0, |b| b.total)).map(|p| json!({"total": total(&p.split), "stops": p.split})),
        "names": names(),
        "week": sum(&|t| day(t, 7)),
        "all": sum(&|_| true),
        "runs": done.iter().rev().take(30).map(|t| json!({"to": t.to, "secs": t.secs, "made": t.made(), "sold": t.sold})).collect::<Vec<_>>(),
    })
}

/// Everything a terminal buys, by name.
fn names() -> Vec<String> {
    let mut v: Vec<String> = crate::trade::market(|m| m.prices.iter().filter(|p| num(p, "price_sell") > 0.0).map(|p| text(p, "commodity_name").to_owned()).collect()).unwrap_or_default();
    v.sort();
    v.dedup();
    v
}

// ---- Asked for ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    What,
    Sell,
    Go,
    Empty,
    /// So much more (or less) of it.
    Add(&'static str, f32),
    Set(&'static str, f32),
}

/// A commodity by what people call it.
fn named(what: &str) -> Option<String> {
    let w = what.trim().trim_start_matches("the ").trim_end_matches(" to").trim();
    match w {
        "rmc" | "r m c" | "recycled material composite" | "recycled material" | "recycled materials" | "composite" => return Some(RMC.into()),
        "cm" | "c m" | "cmat" | "cmats" | "c mat" | "c mats" | "construction material" | "construction materials" => return Some(CM.into()),
        "scrap" | "scrap metal" | "ship scrap" => return Some(SCRAP.into()),
        "" => return None,
        _ => {}
    }
    let all: Vec<(i64, String, String)> = names().into_iter().map(|n| (0, n, String::new())).collect();
    crate::uexask::commodity_in(&all, w)
}

/// "Add 12 SCU of RMC to the hold", "where can I sell my salvage", "what's in the hold".
pub fn ask(t: &str) -> Option<Ask> {
    let mine = ["my hold", "the hold", "my salvage", "the salvage", "our salvage", "my haul", "my load", "this load", "the load", "what's in my hold", "what's in the hold", "this salvage", "everything in my hold", "everything in the hold"];
    let ends = |leads: &[&str]| leads.iter().any(|l| t.strip_prefix(l).is_some_and(|r| mine.contains(&r.trim())));
    if ends(&["what's in ", "what is in ", "what do i have in ", "what have i got in ", "how much is ", "what's ", "check "]) || ["what am i carrying", "what are we carrying", "how full is my hold", "what's my hold worth", "what is my hold worth", "what's my salvage worth", "what is my salvage worth", "how much is my salvage worth", "how much is my hold worth", "how much is my haul worth"].contains(&t) {
        return Some(Ask::What);
    }
    if ends(&["where can i sell ", "where do i sell ", "where should i sell ", "where should we sell ", "where can we sell ", "where to sell ", "best place to sell ", "what's the best place to sell ", "where's the best place to sell ", "who buys ", "who's buying "]) {
        return Some(Ask::Sell);
    }
    if ends(&["take me to sell ", "guide me to sell ", "navigate to sell ", "let's sell ", "sell ", "take me somewhere to sell "]) {
        return Some(Ask::Go);
    }
    if ends(&["empty ", "clear ", "clear out ", "dump ", "i lost ", "we lost "]) || ["my hold is empty", "the hold is empty"].contains(&t) {
        return Some(Ask::Empty);
    }
    let into = ["to my hold", "to the hold", "in my hold", "in the hold", "into my hold", "into the hold", "on board", "aboard", "to my salvage"];
    let out = ["out of my hold", "out of the hold", "from my hold", "from the hold", "off the hold", "off my hold"];
    let cut = |l: &[&str]| l.iter().find_map(|x| t.strip_suffix(x)).map(str::trim);
    let (body, sign, told) = match (cut(&into), cut(&out)) {
        (Some(b), _) => (b, 1.0, true),
        (_, Some(b)) => (b, -1.0, true),
        _ => (t, 1.0, false),
    };
    // "set RMC to 20"
    if let Some((what, n)) = body.strip_prefix("set ").and_then(|r| r.rsplit_once(" to ")) {
        let (n, unit) = n.strip_suffix(" scu").map_or((n, false), |n| (n, true));
        if let (true, Some(n), Some(c)) = (told || unit, crate::voicecat::spoken_number(n), named(what)) {
            return Some(Ask::Set(Box::leak(c.into_boxed_str()), n));
        }
        return None;
    }
    let leads: &[(&str, f32)] = &[("add ", 1.0), ("put ", 1.0), ("log ", 1.0), ("load ", 1.0), ("i've got ", 1.0), ("i have ", 1.0), ("i got ", 1.0), ("we've got ", 1.0), ("we got ", 1.0), ("i picked up ", 1.0), ("i salvaged ", 1.0), ("i mined ", 1.0), ("take ", -1.0), ("remove ", -1.0)];
    let (rest, s) = leads.iter().find_map(|(l, s)| body.strip_prefix(l).map(|r| (r, *s)))?;
    // The number, then "SCU (of)", then what: "2 5" is 2.5 once the point is gone, so it isn't guessed at.
    let (n, what) = match rest.split_once(" scu of ").or_else(|| rest.split_once(" scu ")).or_else(|| rest.split_once(" s c u of ")) {
        Some((n, w)) => (crate::voicecat::spoken_number(n.strip_prefix("another ").unwrap_or(n))?, w),
        None if told => {
            let w: Vec<&str> = rest.split_whitespace().collect();
            let k = (1..w.len()).rev().find(|k| crate::voicecat::spoken_number(&w[..*k].join(" ")).is_some())?;
            (crate::voicecat::spoken_number(&w[..k].join(" "))?, &rest[rest.len() - w[k..].join(" ").len()..])
        }
        None => return None,
    };
    let c = named(what.strip_prefix("of ").unwrap_or(what))?;
    (n > 0.0).then(|| Ask::Add(Box::leak(c.into_boxed_str()), n * s.min(sign)))
}

/// Out loud: "RMC" is what everybody says.
fn say(name: &str) -> &str {
    if name == RMC { "RMC" } else { name }
}

pub fn answer(dir: &Path, snap: &Snapshot, a: Ask) -> String {
    let round3 = |x: f64| aeuc((x / 100.0).round() * 100.0);
    let items = || with(dir, |c, _| c.now.items.clone());
    let system = crate::tradeplan::system_now(snap);
    match a {
        Ask::Add(n, by) => {
            let have = add(dir, n, by as f64);
            return format!("{} {} SCU of {} in the hold.", if by > 0.0 { "Noted:" } else { "Now" }, scu(have), say(n));
        }
        Ask::Set(n, to) => return format!("{} SCU of {} in the hold.", scu(set(dir, n, to as f64)), say(n)),
        Ask::Empty => {
            if items().is_empty() {
                return "The hold was empty already.".into();
            }
            empty(dir);
            return "The hold's empty.".into();
        }
        _ => {}
    }
    let v = items();
    if v.is_empty() {
        return "I don't have anything down for the hold. Tell me what you take aboard: add twelve SCU of RMC.".into();
    }
    let list = v.iter().map(|i| format!("{} {}", scu(i.scu), say(&i.name))).collect::<Vec<_>>().join(", ");
    let Some(p) = plan(&v, std::slice::from_ref(&system)) else {
        return format!("{list}. I don't have market prices, so I can't say what it's worth.");
    };
    if a == Ask::What {
        let w: f64 = p.worth.iter().sum();
        return if w > 0.0 { format!("{list}. Worth about {} at the best prices in {system}.", round3(w)) } else { format!("{list}. Nobody in {system} buys it right now.") };
    }
    let Some(b) = p.best.first() else { return format!("Nobody I know of in {system} takes it right now.") };
    let led = if a == Ask::Go { Some(go(b.term).is_some()) } else { None };
    let mut s = format!("{} pays the most in {system}: about {}", b.name, round3(b.total));
    s += &if b.all {
        " for all of it.".to_owned()
    } else {
        format!(", but it only takes {}.", b.loads.iter().map(|l| format!("{} {}", scu(l.scu), say(&l.name))).collect::<Vec<_>>().join(" and "))
    };
    if !b.all {
        if let Some(o) = p.best.iter().find(|s| s.all) {
            s += &format!(" {} takes everything for {}.", o.name, round3(o.total));
        }
    }
    if p.split.len() > 1 && total(&p.split) > b.total * 1.03 {
        s += &format!(" Over {} stops you'd get {}.", p.split.len(), round3(total(&p.split)));
    }
    match led {
        Some(true) => s += " Navigation is set.",
        Some(false) => s += " I can't find it on the star map, though.",
        None => {}
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn market() -> Market {
        let t = |id: i64, name: &str, sys: &str| json!({"id": id, "name": name, "displayname": name, "star_system_name": sys});
        let p = |term: i64, c: &str, price: f64, want: f64, st: i64| json!({"id_terminal": term, "commodity_name": c, "price_sell": price, "scu_sell": want, "status_sell": st});
        Market {
            terminals: vec![t(1, "Area 18", "Stanton"), t(2, "Rod's Fuel", "Pyro"), t(3, "Orison", "Stanton"), t(4, "Levski", "Nyx")],
            prices: vec![p(1, RMC, 6000.0, 21.0, 3), p(1, SCRAP, 3500.0, 3000.0, 3), p(3, RMC, 7100.0, 0.0, 4), p(3, SCRAP, 3400.0, 500.0, 3), p(2, RMC, 7300.0, 1190.0, 3), p(4, RMC, 9000.0, 50.0, 7)],
            ..Default::default()
        }
    }

    #[test]
    fn where_a_load_sells() {
        let items = [Item { name: RMC.into(), scu: 30.0 }, Item { name: SCRAP.into(), scu: 10.0 }];
        let v = stops(&market(), &items, &["Stanton".into()]);
        assert_eq!(v.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Orison", "Area 18"]);
        assert!(v[0].all && v[0].total == 247_000.0 && v[0].loads[0].unsure);
        // Area 18 wants 21 of the 30.
        assert!(!v[1].all && v[1].total == 161_000.0);
        // Scrap for 100 more each at Area 18.
        let s = split(&v, &items);
        assert_eq!((s.len(), total(&s)), (2, 248_000.0));
        // Anywhere: Levski is full of it.
        assert_eq!(stops(&market(), &items, &[]).len(), 3);
    }

    #[test]
    fn a_trip_from_first_box_to_last_sale() {
        let dir = std::env::temp_dir().join(format!("ss-hold-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let deal = |ms, scu, total| crate::tradelog::Deal { ms, sell: true, name: RMC.into(), scu, total, place: "Orison".into(), ..Default::default() };
        assert_eq!(add(&dir, RMC, 12.0), 12.0);
        assert_eq!(add(&dir, RMC, 4.5), 16.5);
        sold(&dir, &deal(5, 8.0, 56_800.0));
        assert_eq!(with(&dir, |c, _| (c.now.items[0].scu, c.done.len())), (8.5, 0));
        // Eight boxes with eight and a half noted: that's all of it.
        sold(&dir, &deal(6, 8.1, 56_800.0));
        assert_eq!(with(&dir, |c, _| (c.now.items.len(), c.done.len(), c.done[0].made())), (0, 1, 113_600.0));
        unsold(&dir, &deal(6, 8.1, 56_800.0));
        assert_eq!(with(&dir, |c, _| (c.now.items[0].scu, c.done.len())), (8.1, 0));
        // What you never had aboard changes nothing.
        sold(&dir, &crate::tradelog::Deal { name: "Gold".into(), ..deal(7, 4.0, 1.0) });
        empty(&dir);
        assert_eq!(with(&dir, |c, _| c.done.len()), 1);
        let _ = std::fs::remove_file(dir.join("hold.json"));
    }

    #[test]
    fn what_was_meant() {
        assert_eq!(ask("add 12 scu of rmc to the hold"), Some(Ask::Add(RMC, 12.0)));
        assert_eq!(ask("i've got twenty five scu of construction materials"), Some(Ask::Add(CM, 25.0)));
        assert_eq!(ask("put five scrap in the hold"), Some(Ask::Add(SCRAP, 5.0)));
        assert_eq!(ask("take 3 scu of scrap out of the hold"), Some(Ask::Add(SCRAP, -3.0)));
        assert_eq!(ask("set rmc to 20 scu"), Some(Ask::Set(RMC, 20.0)));
        assert_eq!(ask("where can i sell my salvage"), Some(Ask::Sell));
        assert_eq!(ask("what's in my hold"), Some(Ask::What));
        assert_eq!(ask("empty the hold"), Some(Ask::Empty));
        for t in ["add a timer", "set quantum to 20", "i have a question", "take me to the hold", "hold fire", "i've got twenty five contracts", "set speed to 20"] {
            assert_eq!(ask(t), None, "{t}");
        }
    }
}
