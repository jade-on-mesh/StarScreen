//! Tonight's plan on the panels and by voice: the evening planner's stops (plan.rs) on the
//! Navigation page, ticked off as you reach them, changed with a touch or a word.
//!
//! What the panels send is Navigation's own command with an op from 20 on; a stop is meant by its
//! number in the plan. What Navigation should lead to goes through its `APP_CMDS`.

use std::path::Path;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use serde_json::Value as J;

use crate::fields_gen::id;
use crate::navigator::{self, spoken_span};
use crate::plan::{self, Reached, Stop};
use crate::snapshot::Snapshot;
use crate::wire::{truncate_utf8, Value};

/// The first of the panels' ops that is about the plan.
pub const FIRST_OP: u8 = 20;
/// Stops listed at once.
const ROWS: usize = 8;

/// What the last thing asked did, for the panels to show once.
static NOTE: Mutex<String> = Mutex::new(String::new());
static SAID: AtomicI32 = AtomicI32::new(0);
/// The first stop listed, when someone turned the page.
static TOP: Mutex<Option<usize>> = Mutex::new(None);
/// The plan is worked out again right away.
static STALE: Mutex<bool> = Mutex::new(true);

fn note(line: &str) {
    truncate_utf8(line, 62).clone_into(&mut NOTE.lock().expect("plan note"));
    SAID.fetch_add(1, Ordering::Relaxed);
}

fn stale() {
    *STALE.lock().expect("plan stale") = true;
}


/// The plan worked out from where you are.
pub fn worked(dir: &Path) -> J {
    let mut w = plan::worked(dir, &navigator::spot, navigator::me());
    // (What the last touch or press did, for the app.)
    w["note"] = NOTE.lock().expect("plan note").clone().into();
    w["said"] = SAID.load(Ordering::Relaxed).into();
    w
}

/// Navigation leads there now.
pub fn lead(key: Option<String>) {
    if let Some(t) = key.and_then(|k| navigator::Target::parse(&k)) {
        navigator::APP_CMDS.lock().expect("nav cmds").push(navigator::Cmd::Set(t));
    }
}

/// Changes the plan and sends Navigation along when that changes where to go next.
fn change(dir: &Path, f: impl FnOnce(&mut plan::Plan) -> bool) -> bool {
    let (did, to) = plan::change(dir, f);
    lead(to);
    stale();
    did
}

fn add(dir: &Path, s: Stop) -> bool {
    change(dir, |p| {
        let room = p.stops.len() < plan::MOST;
        if room {
            p.stops.push(s);
        }
        room
    })
}

/// Several stops from another list (the gathering list): what was done, to say or show. One for the
/// same thing at the same place takes the old one's.
pub fn add_stops(dir: &Path, stops: Vec<Stop>) -> String {
    if trade_run(dir) {
        return "A trade run is on: its stops are the plan".into();
    }
    let (n, first) = (stops.len(), stops.first().map(|s| s.name.clone()).unwrap_or_default());
    let mut left = 0;
    change(dir, |p| {
        for s in stops {
            let verb = s.what.split(' ').next().unwrap_or("").to_owned();
            if let Some(old) = p.stops.iter_mut().find(|x| !x.done && x.key == s.key && x.name == s.name && x.what.starts_with(&verb)) {
                *old = s;
            } else if p.stops.len() < plan::MOST {
                p.stops.push(s);
            } else {
                left += 1;
            }
        }
        true
    });
    match (n - left, left) {
        (0, _) => full(),
        (1, 0) => format!("{first} is on tonight's plan"),
        (k, 0) => format!("{k} places are on tonight's plan"),
        (k, _) => format!("{k} places are on tonight's plan; it's full now"),
    }
}

/// A place added, and what to say about it.
pub fn add_place(dir: &Path, key: String, name: &str) -> String {
    if plan::now(dir).0.stops.last().is_some_and(|s| s.key == key && s.name == name && !s.done) {
        return format!("{name} is the last stop already");
    }
    if add(dir, Stop { key, name: name.to_owned(), stay_min: 10.0, ..Default::default() }) { format!("Added {name}") } else { full() }
}

/// A friend's plan joined: its stops after yours, those you have already left out.
pub fn join(dir: &Path, from: &str, stops: Vec<(String, String)>, of: usize) -> String {
    let had = stops.len();
    let mut n = 0;
    change(dir, |p| {
        for (key, name) in stops {
            if p.stops.len() < plan::MOST && !p.stops.iter().any(|s| s.key == key && !s.done) {
                p.stops.push(Stop { key, name, stay_min: 10.0, ..Default::default() });
                n += 1;
            }
        }
        n > 0
    });
    match (n, had) {
        (0, 0) => "None of those places is on StarMap".into(),
        (0, _) => format!("You have {from}'s stops already"),
        _ if n < of => format!("Added {n} of {from}'s {of} stops"),
        _ => format!("Joined {from}'s plan: {n} stop{}", if n == 1 { "" } else { "s" }),
    }
}

fn full() -> String {
    format!("The plan is full: {} stops", plan::MOST)
}

fn add_contract(dir: &Path) -> String {
    let live = plan::LIVE.lock().expect("plan live").clone().unwrap_or_default();
    if live.contract_title.is_empty() {
        return "No contract tracked".into();
    }
    if plan::now(dir).0.stops.iter().any(|s| s.what == live.contract_title && !s.done) {
        return "That contract is in the plan already".into();
    }
    let at = navigator::place_said(&live.contract_place);
    let (key, name) = at.unwrap_or_else(|| (String::new(), if live.contract_place.is_empty() { "Where the contract says".into() } else { live.contract_place.clone() }));
    let found = !key.is_empty();
    let s = Stop { key, name: name.clone(), what: live.contract_title, stay_min: live.contract_minutes.unwrap_or(15.0), ..Default::default() };
    match add(dir, s) {
        true if found => format!("Added the contract at {name}"),
        true => "Added the contract, with no place on the map".into(),
        false => full(),
    }
}

/// A refuel: at the nearest place with fuel when that's known. Before the stop the fuel wouldn't
/// last to, else at the end.
fn add_refuel(dir: &Path) -> String {
    let at = crate::services::sites().and_then(|s| navigator::nearest_place(crate::services::FUEL, &s));
    let (key, name) = at.map_or((String::new(), "Any station with fuel".to_owned()), |(t, n, _)| (t.key(), n));
    let short = worked(dir)["refuel_before"].as_u64().map(|n| n as usize);
    let s = Stop { key, name: name.clone(), what: "Refuel".into(), stay_min: 5.0, ..Default::default() };
    let did = change(dir, |p| {
        if p.stops.len() >= plan::MOST {
            return false;
        }
        let k = short.unwrap_or(p.stops.len()).min(p.stops.len());
        p.stops.insert(k, s);
        match p.active {
            // (The refuel comes first now, where it has a place.)
            Some(a) if a == k => p.active = p.first(k),
            Some(a) if a > k => p.active = Some(a + 1),
            _ => {}
        }
        true
    });
    if did { format!("Added a refuel at {name}") } else { full() }
}

fn put_in_order(dir: &Path) -> Option<f64> {
    let (saved, to) = plan::best_order(dir, &navigator::spot, navigator::me());
    lead(to);
    stale();
    saved
}

fn take_back(dir: &Path) -> bool {
    let (did, to) = plan::undo(dir);
    lead(to);
    stale();
    did
}

/// Takes a stop away; the running route goes on to the next.
fn remove(dir: &Path, k: usize) -> bool {
    change(dir, |p| {
        if k >= p.stops.len() {
            return false;
        }
        p.stops.remove(k);
        p.active = match p.active {
            Some(a) if a > k => Some(a - 1),
            Some(a) if a == k => (k..p.stops.len()).find(|&i| p.goes(i)),
            a => a,
        };
        true
    })
}

fn swap(dir: &Path, k: usize, with: usize) -> bool {
    change(dir, |p| {
        if k >= p.stops.len() || with >= p.stops.len() {
            return false;
        }
        p.stops.swap(k, with);
        p.active = p.active.map(|a| if a == k { with } else if a == with { k } else { a });
        true
    })
}

/// Ticks a stop off, or opens it again.
fn tick_off(dir: &Path, k: usize) -> bool {
    change(dir, |p| {
        let Some(s) = p.stops.get_mut(k) else { return false };
        s.done = !s.done;
        true
    })
}

pub fn trade_run(dir: &Path) -> bool {
    crate::tradeplan::run(dir).is_some_and(|r| !r.over)
}

/// A touch on a panel. `row` gives the picker's row (key, name), `dest` is where Navigation leads.
pub fn panel(dir: &Path, op: u8, arg: i16, row: impl Fn(usize) -> Option<(String, String)>, dest: Option<String>) {
    let k = usize::try_from(arg).unwrap_or(usize::MAX);
    stale();
    // The trade run's stops belong to it: they're only looked at here.
    if trade_run(dir) && !matches!(op, 20 | 26 | 27 | 37) {
        note("A trade run is on: change it on the TRADE page");
        return;
    }
    match op {
        20 => {
            let to = if trade_run(dir) {
                // (Only where Navigation leads: what's done stays the run's.)
                plan::now(dir).0.stops.get(k).map(|s| s.key.clone())
            } else {
                change(dir, |p| p.stops.get_mut(k).is_some_and(|s| std::mem::replace(&mut s.done, false)));
                plan::now(dir).0.goes(k).then(|| plan::start(dir, k)).flatten()
            };
            match &to {
                Some(_) => note(&format!("Course set: {}", plan::now(dir).0.stops.get(k).map_or("", |s| s.name.as_str()))),
                None => note("That stop has no place on the map"),
            }
            lead(to);
        }
        21 => {
            tick_off(dir, k);
        }
        22 => {
            remove(dir, k);
        }
        23 if k > 0 => {
            swap(dir, k, k - 1);
        }
        24 => {
            swap(dir, k, k.saturating_add(1));
        }
        25 => note(&match put_in_order(dir) {
            Some(s) => format!("Saves {}", crate::navcore::fmt_time(s)),
            None => "That's the best order already".into(),
        }),
        26 => match resume(dir) {
            Some(s) => note(&format!("Course set: {}", s.name)),
            None => note("No stop with a place on the map yet"),
        },
        27 => plan::stop_route(dir),
        28 => {
            if let Some((key, name)) = row(k) {
                note(&add_place(dir, key, &name));
            }
        }
        29 => note(&add_contract(dir)),
        30 => note(&add_refuel(dir)),
        31 => match dest.and_then(|d| navigator::place_pos(&d).map(|p| (d, p.0))) {
            Some((key, name)) => note(&add_place(dir, key, &name)),
            None => note("No destination set"),
        },
        33 => {
            clear(dir);
        }
        34 => note(if take_back(dir) { "Put back" } else { "Nothing to undo" }),
        35 | 36 => {
            change(dir, |p| {
                p.stops.get_mut(k).is_some_and(|s| {
                    s.stay_min = (s.stay_min + if op == 35 { 5.0 } else { -5.0 }).clamp(0.0, 600.0);
                    true
                })
            });
        }
        37 => {
            let n = plan::now(dir).0.stops.len();
            let mut top = TOP.lock().expect("plan top");
            let at = top.unwrap_or(0) as i64 + i64::from(arg) * ROWS as i64;
            *top = Some(at.clamp(0, (n.saturating_sub(1) / ROWS * ROWS) as i64) as usize);
        }
        _ => {}
    }
}

fn clear(dir: &Path) -> bool {
    change(dir, |p| {
        *p = plan::Plan::default();
        true
    })
}

/// Goes to the stop the route was at, or the first still open.
fn resume(dir: &Path) -> Option<Stop> {
    let (p, _) = plan::now(dir);
    let to = plan::start(dir, p.active.unwrap_or(0));
    stale();
    let (p, _) = plan::now(dir);
    let s = p.stops.get(p.active?).cloned();
    lead(to);
    s
}

// ---- On the panels --------------------------------------------------------------------------

type Out = Vec<(u16, Value)>;

fn txt(s: &str) -> Value {
    if s.is_empty() { Value::Absent } else { Value::Str(truncate_utf8(s, 63).to_owned()) }
}

/// The clock it'll be in so many seconds.
fn clock(s: f64) -> String {
    (chrono::Local::now() + chrono::Duration::seconds(s as i64)).format("%H:%M").to_string()
}

fn left_words(w: &J) -> String {
    format!("{}{}", crate::navcore::fmt_time(w["total_s"].as_f64().unwrap_or(0.0)), if w["untimed"] == true { " +" } else { "" })
}

/// The panels' fields from the plan worked out.
fn fields(w: &J, top: Option<usize>, trading: bool) -> Out {
    let none = Vec::new();
    let rows = w["rows"].as_array().unwrap_or(&none);
    let done = rows.iter().filter(|r| r["stop"]["done"] == true).count();
    let active = rows.iter().position(|r| r["active"] == true);
    let next = active.or_else(|| rows.iter().position(|r| r["stop"]["done"] != true));
    // The page with the next stop on it, unless another was turned to.
    let page = |k: usize| k / ROWS * ROWS;
    let top = top.filter(|&t| t < rows.len()).unwrap_or_else(|| page(next.unwrap_or(0)));
    let short = w["refuel_before"].as_u64().map(|k| k as usize);
    let text = |r: &J, k: &str| r["stop"][k].as_str().unwrap_or("").replace('|', "/");
    let at = |r: &J| r["at_s"].as_f64().map(clock).unwrap_or_default();
    let pct = |v: &J| v.as_f64().map_or(-1, |f| (f * 100.0).round() as i64);
    let mut out: Out = Vec::new();
    let sum = (!rows.is_empty()).then(|| {
        let end = if w["untimed"] == true || done == rows.len() { String::new() } else { clock(w["total_s"].as_f64().unwrap_or(0.0)) };
        format!("{}|{}|{done}|{}|{end}|{}|{}|{:.0}|{top}|{}|{}", u8::from(active.is_some()), rows.len(), left_words(w), pct(&w["fuel_used"]), pct(&w["fuel_now"]), w["profit"].as_f64().unwrap_or(0.0), u8::from(w["undo"] == true), u8::from(trading))
    });
    // (An empty plan can still have a change to take back.)
    out.push((id::PLAN_SUM, txt(&sum.unwrap_or_else(|| if w["undo"] == true { "0|0|0||||||0|1|0".into() } else { String::new() }))));
    out.push((id::PLAN_NEXT, txt(&next.map_or(String::new(), |k| format!("{}|{}|{}|{}|{}", k + 1, rows.len(), truncate_utf8(&text(&rows[k], "name"), 26), at(&rows[k]), text(&rows[k], "what"))))));
    let warn = match short.and_then(|k| rows.get(k)) {
        Some(r) => format!("Quantum fuel runs out before {}", text(r, "name")),
        None => String::new(),
    };
    out.push((id::PLAN_WARN, txt(&warn)));
    for i in 0..ROWS {
        let k = top + i;
        let line = rows.get(k).map(|r| {
            let l = &r["leg"];
            let secs = || crate::navcore::fmt_time(l["s"].as_f64().unwrap_or(0.0));
            let dist = l["dist"].as_str().unwrap_or("");
            let way = if r["stop"]["done"] == true || l.is_null() {
                String::new()
            } else if l["other_system"] == true {
                format!("G{}", l["to"].as_str().unwrap_or(""))
            } else if l["here"] == true {
                "H".into()
            } else {
                format!("{}{dist}, {}", if l["jump"] == true { 'Q' } else { 'F' }, secs())
            };
            let state = if r["stop"]["done"] == true { 2 } else if r["active"] == true { 1 } else if short == Some(k) { 3 } else if r["found"] != true || text(r, "key").is_empty() && !text(r, "name").to_lowercase().contains("fuel") { 4 } else { 0 };
            format!("{k}|{state}|{way}|{}|{:.0}|{}", at(r), r["stop"]["stay_min"].as_f64().unwrap_or(0.0), text(r, "name"))
        });
        out.push((id::PLAN_ROW_0 + i as u16, txt(&line.unwrap_or_default())));
        out.push((id::PLAN_WHAT_0 + i as u16, txt(&rows.get(k).map(|r| text(r, "what")).unwrap_or_default())));
    }
    out
}

pub fn publish(dir: &Path, snap: &mut Snapshot) {
    static OUT: Mutex<Option<(Instant, Out)>> = Mutex::new(None);
    let mut g = OUT.lock().expect("plan out");
    let again = std::mem::take(&mut *STALE.lock().expect("plan stale"));
    if again || g.as_ref().is_none_or(|o| o.0.elapsed().as_secs() >= 2) {
        let top = *TOP.lock().expect("plan top");
        *g = Some((Instant::now(), fields(&worked(dir), top, trade_run(dir))));
    }
    if let Some((_, v)) = g.as_ref() {
        for (f, x) in v {
            snap.put(*f, x.clone());
        }
    }
    snap.put(id::PLAN_NOTE, txt(&NOTE.lock().expect("plan note")));
    snap.put(id::PLAN_SAID, Value::I32(SAID.load(Ordering::Relaxed)));
}

// ---- By voice -------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Show,
    /// Everything on it, or only what's next.
    What,
    Next,
    HowLong,
    Start,
    Stop,
    Skip,
    Done,
    Best,
    Undo,
    Clear,
    Contract,
    Refuel,
    Here,
    Add(&'static str),
    Remove(&'static str),
}

/// What people call it. (The longer first: "my plan for tonight" has "my plan" in it.)
const NAMES: [&str; 13] = ["my plan for tonight", "the plan for tonight", "our plan for tonight", "the plan for the evening", "tonight's plan", "tonights plan", "this evening's plan", "the evening plan", "the evening's plan", "the evening planner", "our plan", "the plan", "my plan"];

/// "Add Area 18 to the plan", "what's next", "start tonight's plan" (folded).
pub fn ask(t: &str) -> Option<Ask> {
    match t {
        "what's next" | "what is next" | "what's our next stop" | "what is our next stop" | "what is my next stop" | "what's the next stop" | "what is the next stop" | "where to next" | "where next" | "where are we going next" | "where do we go next" | "where am i going next" => return Some(Ask::Next),
        "skip the next stop" | "skip that stop" | "skip this one" => return Some(Ask::Skip),
        "we're done here" | "i'm done here" | "we are done here" | "i am done here" | "tick this off" | "tick this stop off" | "tick off this stop" | "that's this stop done" => return Some(Ask::Done),
        "how long will the evening take" | "how long will tonight take" | "when will we be done tonight" | "when will i be done tonight" | "what time will we be done" | "what time will i be done" | "how much is left tonight" => return Some(Ask::HowLong),
        _ => {}
    }
    let name = NAMES.iter().find(|n| t.contains(**n))?;
    // ("The plan" of something else, and what only sounds like it.)
    let i = t.find(name)?;
    let (before, after) = (t[..i].trim(), t[i + name.len()..].trim());
    if after.starts_with(|c: char| c.is_alphanumeric()) && !["in the best order", "in order", "in the shortest order", "back", "take", "off", "out", "say", "look like", "tonight", "again", "over", "for me", "up", "so far"].contains(&after) || after.starts_with('\'') {
        return None;
    }
    if t[..i].ends_with(|c: char| c.is_alphanumeric()) {
        return None;
    }
    let leak = |s: &str| -> &'static str { Box::leak(s.to_owned().into_boxed_str()) };
    // "add X to", "take X off".
    if let Some((x, _)) = [" to", " on", " onto", " in", " into"].iter().find_map(|w| before.strip_suffix(w)).and_then(|b| ["add ", "put ", "stick ", "include ", "write "].iter().find_map(|v| b.strip_prefix(v)).map(|x| (x.trim(), ()))) {
        return match x {
            "" => None,
            "the contract" | "this contract" | "my contract" | "that contract" | "the mission" | "this mission" | "my mission" | "contract" => Some(Ask::Contract),
            "a refuel" | "a refuel stop" | "refuel" | "refueling" | "refuelling" | "fuel" | "a fuel stop" | "a stop for fuel" | "a refueling stop" | "a refuelling stop" => Some(Ask::Refuel),
            "my destination" | "the destination" | "our destination" | "this destination" | "where i'm going" | "where we're going" | "it" | "that" | "this" => Some(Ask::Here),
            _ => Some(Ask::Add(leak(x.strip_prefix("a stop at ").or_else(|| x.strip_prefix("a stop in ")).unwrap_or(x)))),
        };
    }
    if let Some(x) = [" off", " from", " out of", " off of"].iter().find_map(|w| before.strip_suffix(w)).and_then(|b| ["take ", "remove ", "drop ", "cross ", "delete ", "strike "].iter().find_map(|v| b.strip_prefix(v))) {
        return Some(Ask::Remove(leak(x.trim())));
    }
    let is = |l: &[&str]| l.contains(&before);
    Some(match (before, after) {
        (_, "in the best order" | "in order" | "in the shortest order") if is(&["put"]) => Ask::Best,
        (_, "back") if is(&["put", "bring", "get"]) => Ask::Undo,
        ("how long will" | "how long does", "take") => Ask::HowLong,
        _ if is(&["how long is", "how long is left on", "how much is left on", "how much is left of", "how long until we finish", "when do we finish", "when will we finish", "how long is left of", "when are we done with"]) => Ask::HowLong,
        _ if is(&["show", "show me", "open", "bring up", "display", "pull up", "let me see"]) => Ask::Show,
        _ if is(&["what's next on", "what is next on", "what's next in", "what comes next on", "next on", "next stop on"]) => Ask::Next,
        _ if is(&["what's", "what is", "what's on", "what is on", "what's in", "read", "read me", "read out", "tell me", "go over", "run through", "remind me of", "what's left on", "what is left on", "what does"]) => Ask::What,
        _ if is(&["start", "begin", "run", "resume", "continue", "continue with", "carry on with", "follow", "go on with", "get back to", "back to", "let's start", "start on", "restart", "stick to"]) => Ask::Start,
        _ if is(&["stop", "pause", "end", "halt", "leave"]) => Ask::Stop,
        _ if is(&["clear", "delete", "scrap", "wipe", "forget", "cancel", "empty", "clear out", "throw out"]) => Ask::Clear,
        _ if is(&["sort", "sort out", "optimise", "optimize", "reorder", "find the best order for", "best order for", "shorten", "what's the best order for"]) => Ask::Best,
        _ if is(&["undo", "restore", "bring back", "undo the change to", "undo that on"]) => Ask::Undo,
        _ => return None,
    })
}

fn count(n: usize, what: &str) -> String {
    format!("{} {what}{}", crate::voicecat::number_words(n as u32), if n == 1 { "" } else { "s" })
}

fn cap(s: String) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// "Area 18: deliver the parcels".
fn stop_words(r: &J) -> String {
    let (n, w) = (r["stop"]["name"].as_str().unwrap_or(""), r["stop"]["what"].as_str().unwrap_or(""));
    if w.is_empty() || w == n { n.to_owned() } else { format!("{n}: {w}") }
}

/// How long the way to a row's stop takes, said after its name.
fn way_words(r: &J) -> String {
    let l = &r["leg"];
    if l["other_system"] == true {
        format!(" That's through a jump point to {}.", l["to"].as_str().unwrap_or("another system"))
    } else if l["here"] == true {
        " You're there already.".into()
    } else {
        l["s"].as_f64().map(|s| format!(" About {} away.", spoken_span(s))).unwrap_or_default()
    }
}

const EMPTY: &str = "There's nothing on tonight's plan yet. Say: add, a place, to the plan.";

/// What to say, having done it. `dest` is where Navigation leads now.
pub fn answer(dir: &Path, a: Ask, dest: Option<String>) -> String {
    let trading = trade_run(dir);
    if trading {
        match a {
            Ask::Next => return crate::tradeplan::next_spoken(dir),
            Ask::Skip | Ask::Done => {
                crate::tradeplan::enough(dir);
                return crate::tradeplan::next_spoken(dir);
            }
            Ask::Best | Ask::Undo | Ask::Clear | Ask::Contract | Ask::Refuel | Ask::Here | Ask::Add(_) | Ask::Remove(_) | Ask::Start => return "You're on a trade run, and its stops are the plan. Say stop the trade run first.".into(),
            Ask::Stop => {
                crate::tradeplan::stop(dir);
                return "Trade run stopped.".into();
            }
            Ask::Show | Ask::What | Ask::HowLong => {}
        }
    }
    let (p, _) = plan::now(dir);
    let open = p.stops.iter().filter(|s| !s.done).count();
    let line = match a {
        Ask::Add(x) => match navigator::place_said(x) {
            Some((key, name)) => add_place(dir, key, &name),
            None => format!("I don't know a place called {x}"),
        },
        Ask::Contract => add_contract(dir),
        Ask::Refuel => add_refuel(dir),
        Ask::Here => match dest.and_then(|d| navigator::place_pos(&d).map(|p| (d, p.0))) {
            Some((key, name)) => add_place(dir, key, &name),
            None => "There's no destination set to add".into(),
        },
        Ask::Undo => if take_back(dir) { "Done, it's back the way it was".into() } else { "There's nothing to take back".into() },
        _ if p.stops.is_empty() => return EMPTY.into(),
        Ask::Remove(x) => {
            let words = |s: &str| crate::voicecat::digits(&s.to_lowercase()).chars().filter(|c| c.is_alphanumeric()).collect::<String>();
            let q = words(x.strip_prefix("the ").unwrap_or(x));
            let hit = |s: &Stop| words(&s.name).contains(&q) || words(&s.what).contains(&q);
            match (0..p.stops.len()).filter(|&k| !q.is_empty() && hit(&p.stops[k])).min_by_key(|&k| p.stops[k].done) {
                Some(k) => {
                    remove(dir, k);
                    format!("{} is off the plan", p.stops[k].name)
                }
                None => format!("{x} isn't on the plan"),
            }
        }
        Ask::Clear => {
            clear(dir);
            "The plan is cleared. Say bring back the plan if you didn't mean that".into()
        }
        Ask::Stop => {
            plan::stop_route(dir);
            stale();
            "The plan is on hold. Your destination stays".into()
        }
        Ask::Best => match put_in_order(dir) {
            Some(s) => format!("Done. That saves about {}", spoken_span(s)),
            None if open < 2 => "There's only one stop left".into(),
            None => "That's the best order already".into(),
        },
        Ask::Start => return match resume(dir) {
            Some(_) => next_line(&worked(dir), "First stop"),
            None => "None of the stops has a place on the map, so I can't set a course".into(),
        },
        Ask::Done => {
            // The stop you're heading for if you're at it, or the one you're standing at.
            let at = navigator::me().and_then(|m| (0..p.stops.len()).find(|&k| !p.stops[k].done && navigator::spot(&p.stops[k].key).is_some_and(|s| plan::apart(&s, &m).is_some_and(|d| d < 3e3))));
            let moved_on = p.active.is_some_and(|k| k > 0 && p.stops[k - 1].done) && at.is_none();
            let k = at.or(if moved_on { None } else { p.active.or_else(|| p.first(0)) });
            if let Some(k) = k {
                change(dir, |p| {
                    let to = p.stops[k..].iter().take_while(|s| s.key == p.stops[k].key && s.name == p.stops[k].name).count();
                    p.stops[k..k + to].iter_mut().for_each(|s| s.done = true);
                    true
                });
            }
            let w = worked(dir);
            lead(plan::now(dir).0.course());
            return next_line(&w, "Next stop");
        }
        Ask::Skip => {
            let Some(k) = p.active.or_else(|| p.first(0)) else { return "That was the last stop.".into() };
            let Some(next) = (k + 1..p.stops.len()).find(|&i| p.goes(i)) else {
                plan::stop_route(dir);
                stale();
                return format!("There's nothing after {}, so the plan is on hold.", p.stops[k].name);
            };
            lead(plan::start(dir, next));
            stale();
            return format!("Skipping {}. {}", p.stops[k].name, next_line(&worked(dir), "Next stop"));
        }
        Ask::Next => return next_line(&worked(dir), "Next stop"),
        Ask::HowLong => {
            let w = worked(dir);
            if open == 0 {
                return "Everything on the plan is done.".into();
            }
            let s = w["total_s"].as_f64().unwrap_or(0.0);
            let gate = if w["untimed"] == true { ", and the way through the jump point on top" } else { "" };
            return format!("{} left, about {}{gate}.{}", cap(count(open, "stop")), spoken_span(s), if gate.is_empty() { format!(" We'd be done around {}.", clock(s)) } else { String::new() });
        }
        Ask::Show | Ask::What => {
            let w = worked(dir);
            let none = Vec::new();
            let left: Vec<String> = w["rows"].as_array().unwrap_or(&none).iter().filter(|r| r["stop"]["done"] != true).map(stop_words).collect();
            if left.is_empty() {
                return format!("Everything on the plan is done: {}.", count(p.stops.len(), "stop"));
            }
            let more = left.len().saturating_sub(5);
            let list = left.iter().take(5).cloned().collect::<Vec<_>>().join(". Then ");
            return format!("{} to go. {list}{}. About {} in all.{}", cap(count(left.len(), "stop")), if more > 0 { format!(", and {more} more") } else { String::new() }, spoken_span(w["total_s"].as_f64().unwrap_or(0.0)), fuel_words(&w));
        }
    };
    format!("{line}.")
}

fn fuel_words(w: &J) -> String {
    w["refuel_before"].as_u64().and_then(|k| w["rows"][k as usize]["stop"]["name"].as_str()).map(|n| format!(" The quantum fuel won't last to {n}: add a refuel.")).unwrap_or_default()
}

fn next_line(w: &J, lead_in: &str) -> String {
    let none = Vec::new();
    let rows = w["rows"].as_array().unwrap_or(&none);
    let Some(r) = rows.iter().find(|r| r["active"] == true).or_else(|| rows.iter().find(|r| r["stop"]["done"] != true)) else {
        return if rows.is_empty() { EMPTY.into() } else { "That's everything on the plan done.".into() };
    };
    let fuel = if w["refuel_before"].as_u64().is_some_and(|k| rows.get(k as usize) == Some(r)) { " The quantum fuel won't last that far: refuel first." } else { "" };
    format!("{lead_in}, {}.{}{fuel}", stop_words(r), way_words(r))
}

fn and_list(l: &[String]) -> String {
    match l.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => l.join(""),
    }
}

/// A stop reached on the way: what's said then. Nothing on a trade run, which speaks for itself.
pub fn reached(dir: &Path, r: &Reached) -> Option<String> {
    stale();
    *TOP.lock().expect("plan top") = None;
    lead(r.next.as_ref().map(|s| s.key.clone()));
    if trade_run(dir) {
        return None;
    }
    let here = r.at.first()?;
    let todo: Vec<&str> = r.at.iter().map(|s| s.what.trim()).filter(|w| !w.is_empty()).collect();
    let mut say = format!("We're at {}.", here.name);
    if !todo.is_empty() {
        say.push_str(&format!(" To do here: {}.", todo.join(", then ")));
    }
    match &r.next {
        Some(_) => say.push_str(&format!(" {}", next_line(&worked(dir), "After that"))),
        None if r.open.is_empty() => say.push_str(" That's the last stop on tonight's plan."),
        None => say.push_str(&format!(" That's the last one, but {} {} still open. Say start the plan to go there.", and_list(&r.open), if r.open.len() == 1 { "is" } else { "are" })),
    }
    Some(say)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fold(t: &str) -> String {
        crate::voice::fold(t, "computer")
    }

    #[test]
    fn asked_every_which_way() {
        for (t, a) in [
            ("Show me tonight's plan.", Ask::Show),
            ("Open the plan", Ask::Show),
            ("What's on the plan tonight?", Ask::What),
            ("Read me my plan for tonight", Ask::What),
            ("Where to next?", Ask::Next),
            ("What's next on tonight's plan?", Ask::Next),
            ("Let's start the plan", Ask::Start),
            ("Carry on with the plan", Ask::Start),
            ("Pause the plan", Ask::Stop),
            ("Skip this one", Ask::Skip),
            ("We're done here", Ask::Done),
            ("How long will the plan take?", Ask::HowLong),
            ("When will we be done tonight?", Ask::HowLong),
            ("Put the plan in the best order", Ask::Best),
            ("Optimize my plan", Ask::Best),
            ("Add Area 18 to the plan", Ask::Add("area 18")),
            ("Can you put Everus Harbor on tonight's plan please", Ask::Add("everus harbor")),
            ("Add a stop at Levski to my plan for tonight", Ask::Add("levski")),
            ("Add the contract to the plan", Ask::Contract),
            ("Add a refuel stop to the plan", Ask::Refuel),
            ("Add my destination to the plan", Ask::Here),
            ("Take Levski off the plan", Ask::Remove("levski")),
            ("Remove the refuel from tonight's plan", Ask::Remove("the refuel")),
            ("Clear the plan", Ask::Clear),
            ("Put the plan back", Ask::Undo),
        ] {
            assert_eq!(ask(&fold(t)), Some(a), "{t}");
            assert!(crate::voice::command_by_text(t, "computer").is_some(), "{t}");
        }
        for t in ["plan me a trade route", "show the floor plan", "what's the plan of attack", "the planet's name", "show the planet", "what's next on the trade run", "start the trade run", "file the flight plan", "add a timer", "what's my plan's name", "what do you think of the plan", "add gold to my list", "done", "how long is the flight", "is that the plan"] {
            assert_eq!(ask(&fold(t)), None, "{t}");
        }
    }

    fn sys(name: &str) -> J {
        serde_json::json!({"key": "body:1", "name": name, "what": "", "stay_min": 10.0, "profit": 0.0, "done": false})
    }

    #[test]
    fn what_the_panels_get() {
        let mut rows: Vec<J> = (0..10).map(|i| serde_json::json!({"stop": sys(&format!("Stop|{i}")), "leg": {"dist": "24.1 Gm", "s": 200.0, "jump": true}, "found": true, "active": i == 9, "at_s": 60.0})).collect();
        for r in &mut rows[..9] {
            r["stop"]["done"] = true.into();
        }
        rows[8]["stop"]["what"] = "Deliver the parcels".into();
        let w = serde_json::json!({"rows": rows, "total_s": 800.0, "untimed": false, "fuel_used": 0.124, "fuel_now": 0.8, "refuel_before": 9, "profit": 1500.0, "undo": true});
        let f = fields(&w, None, false);
        let get = |i: u16| match f.iter().find(|x| x.0 == i).map(|x| &x.1) { Some(Value::Str(s)) => s.clone(), _ => String::new() };
        let end = clock(800.0);
        assert_eq!(get(id::PLAN_SUM), format!("1|10|9|13 min|{end}|12|80|1500|8|1|0"));
        // The page with the next stop; the rest of it empty.
        assert!(get(id::PLAN_ROW_0).starts_with("8|2||"), "{}", get(id::PLAN_ROW_0));
        assert_eq!(get(id::PLAN_WHAT_0), "Deliver the parcels");
        assert!(get(id::PLAN_ROW_0 + 1).starts_with("9|1|Q24.1 Gm, 3 min|") && get(id::PLAN_ROW_0 + 1).ends_with("|10|Stop/9"));
        assert_eq!(get(id::PLAN_ROW_0 + 2), "");
        assert_eq!(get(id::PLAN_WARN), "Quantum fuel runs out before Stop/9");
        assert!(get(id::PLAN_NEXT).starts_with("10|10|Stop/9|"));
        assert!(fields(&w, Some(0), false).iter().any(|x| x.0 == id::PLAN_ROW_0 && matches!(&x.1, Value::Str(s) if s.starts_with("0|2|"))));
        // Nothing planned: nothing to show.
        assert!(fields(&serde_json::json!({"rows": []}), None, false).iter().all(|x| x.1 == Value::Absent));
    }

    #[test]
    fn touches_and_undo() {
        let _g = plan::LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("ss-tonight-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let row = |i: usize| (i < 3).then(|| (format!("poi:{}", i + 1), ["Levski", "Area18", "Orison"][i].to_owned()));
        let go = |op: u8, arg: i16| panel(&dir, op, arg, row, None);
        let names = || plan::now(&dir).0.stops.iter().map(|s| if s.done { format!("({})", s.name) } else { s.name.clone() }).collect::<Vec<_>>().join(" ");
        for i in [0, 1, 1, 2, 7] {
            go(28, i);
        }
        assert_eq!(names(), "Levski Area18 Orison", "the same place twice in a row is one stop");
        go(26, 0);
        assert_eq!(plan::now(&dir).0.active, Some(0));
        go(24, 0);
        assert_eq!((names().as_str(), plan::now(&dir).0.active), ("Area18 Levski Orison", Some(1)));
        go(23, 0);
        go(24, 2);
        assert_eq!(names(), "Area18 Levski Orison", "nowhere to go past the ends");
        // Ticked off by hand: the route goes on; opened again with "set course".
        go(21, 1);
        assert_eq!((names().as_str(), plan::now(&dir).0.active), ("Area18 (Levski) Orison", Some(2)));
        go(20, 1);
        assert_eq!((names().as_str(), plan::now(&dir).0.active), ("Area18 Levski Orison", Some(1)));
        go(35, 1);
        go(35, 1);
        go(36, 1);
        assert_eq!(plan::now(&dir).0.stops[1].stay_min, 15.0);
        go(22, 1);
        assert_eq!((names().as_str(), plan::now(&dir).0.active), ("Area18 Orison", Some(1)));
        go(34, 0);
        assert_eq!(names(), "Area18 Levski Orison");
        go(33, 0);
        assert_eq!(names(), "");
        assert_eq!(answer(&dir, Ask::Undo, None), "Done, it's back the way it was.");
        assert_eq!(answer(&dir, Ask::Remove("area eighteen"), None), "Area18 is off the plan.");
        assert_eq!(answer(&dir, Ask::Done, None), "Next stop, Orison.");
        assert_eq!(answer(&dir, Ask::Skip, None), "There's nothing after Orison, so the plan is on hold.");
        assert_eq!(answer(&dir, Ask::HowLong, None), format!("One stop left, about 10 minutes. We'd be done around {}.", clock(600.0)));
        // What's said on the way in.
        let s = |n: &str, w: &str| Stop { name: n.into(), what: w.into(), key: "poi:9".into(), ..Default::default() };
        let r = Reached { at: vec![s("Levski", "Sell the ore"), s("Levski", "Pick up parcels")], next: None, open: vec!["Orison".into()] };
        assert_eq!(reached(&dir, &r).unwrap(), "We're at Levski. To do here: Sell the ore, then Pick up parcels. That's the last one, but Orison is still open. Say start the plan to go there.");
        navigator::APP_CMDS.lock().unwrap().clear();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An evening with StarMap's real places: `SS_STARMAP` is a folder with its two files.
    #[test]
    #[ignore = "needs StarMap's files"]
    fn an_evening_on_the_real_map() {
        let _g = plan::LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::starmap::from_folder(Path::new(&std::env::var("SS_STARMAP").unwrap()));
        let dir = std::env::temp_dir().join(format!("ss-evening-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // (UEX's terminals, for the stations StarMap doesn't have.)
        if let Ok(f) = std::env::var("SS_UEX") {
            let j: J = serde_json::from_slice(&std::fs::read(f).unwrap()).unwrap();
            crate::trade::set_market(crate::trade::Market { terminals: j["data"].as_array().unwrap().clone(), ..Default::default() });
        }
        for n in ["area 18", "area eighteen", "everus harbor", "levski", "grim hex", "orison", "lorville", "new babbage", "daymar", "hurston", "pyro five", "ruin station", "checkmate", "port tressler", "baijini point", "seraphim station", "samson and sons", "shubin mining facility", "the aaron halo", "hur l1", "arc l one", "levsky", "new babage", "grimhex", "babbage", "nowhere at all"] {
            println!("{n:24} {:?}", navigator::place_said(n));
        }
        {
            let everus = navigator::spot(&navigator::place_said("hurston").unwrap().0).unwrap();
            let mut v = navigator::VIEW.lock().unwrap();
            v.pos = Some(everus.1);
            v.system = everus.0;
        }
        if let Ok(d) = std::env::var("SS_FLIGHTS") {
            let mut seen = std::collections::BTreeSet::new();
            for f in std::fs::read_dir(d).unwrap().flatten() {
                crate::recorder::each_frame(&f.path(), |s, _| {
                    let t = |i| if let Value::Str(x) = s.get(i) { x.clone() } else { String::new() };
                    seen.insert([id::LOC_BODY, id::LOC_L2, id::LOC_L3, id::LOC_L4, id::LOC_L5, id::LOC_PLACE].map(t).join(" / "));
                });
            }
            println!("{}", seen.into_iter().collect::<Vec<_>>().join("\n"));
        }
        for q in ["Add Everus Harbor to the plan", "Add New Babbage to the plan", "Add Lorville to the plan", "Add Area 18 to the plan", "Add Orison to the plan", "Add Levski to the plan", "What's on the plan?", "Put the plan in the best order", "Start the plan", "How long will the evening take?", "Skip this stop", "What's my next stop?", "We're done here", "Take Orison off the plan", "Put the plan back"] {
            let Some((_, crate::voice::Cmd::Tonight(a))) = crate::voice::command_by_text(q, "computer") else { panic!("{q}") };
            println!("- {q}\n  {}", answer(&dir, a, None));
        }
        for (f, v) in fields(&worked(&dir), None, false) {
            if v != Value::Absent {
                println!("{f:04X} {v:?}");
            }
        }
        let key = plan::now(&dir).0.course().unwrap();
        let r = plan::tick(&dir, &Snapshot::empty(), &Snapshot::empty(), Some(&key)).unwrap();
        println!("{:?}", reached(&dir, &r));
        *navigator::VIEW.lock().unwrap() = navigator::View::default();
        navigator::APP_CMDS.lock().unwrap().clear();
    }
}
