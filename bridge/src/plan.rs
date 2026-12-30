//! Evening planner: tonight's stops (places, the tracked contract, trade runs) joined into one
//! route, with the time and quantum fuel each leg takes, a refuel warning when the fuel won't last,
//! and the route handed to Navigation one stop at a time.
//!
//! Times and fuel come from your own jumps: while you're in quantum, the game says how far is left,
//! how long until arrival and how much fuel you have, so each finished jump teaches StarScreen that
//! ship's drive (time = a fixed part for spool-up and slowing + distance ÷ speed; fuel per Gm), kept
//! in `qt_jumps.json`. Until a ship has jumped once, times are a rough guess and fuel isn't shown.
//! The plan itself is yours (`plan.json`) and stays in the app.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};

use crate::fields_gen::id;
use crate::snapshot::Snapshot;
use crate::wire::Value;

/// A rough drive before StarScreen has timed one of yours: m/s and seconds of spool and slowing.
const GUESS_SPEED: f64 = 1.5e8;
const GUESS_FIXED_S: f64 = 30.0;
const KEEP_JUMPS: usize = 20;
/// The most stops a plan takes.
pub const MOST: usize = 30;
/// What a trip to another system counts as when the stops are put in order: longer than any jump.
const GATE_S: f64 = 1200.0;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Stop {
    /// A Navigation place ("poi:12", "body:3"), or empty for a stop with no place (refuel at any station).
    #[serde(default)]
    pub key: String,
    pub name: String,
    /// What you do there ("Pick up cargo", the contract's title, "Sell Laranite").
    #[serde(default)]
    pub what: String,
    /// Minutes spent there.
    #[serde(default)]
    pub stay_min: f64,
    /// aUEC expected there (a trade run's profit from UEX), 0 if none.
    #[serde(default)]
    pub profit: f64,
    /// Been there (ticked off on arrival, or by hand).
    #[serde(default)]
    pub done: bool,
}

impl Stop {
    /// A stop that fills the tank: said in what you do there, or a fuel stop with no place yet.
    pub fn refuels(&self) -> bool {
        self.what.to_lowercase().contains("refuel") || (self.key.is_empty() && self.name.to_lowercase().contains("fuel"))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub stops: Vec<Stop>,
    /// The stop Navigation is taking you to, while the route is running.
    #[serde(default)]
    pub active: Option<usize>,
}

/// One finished jump: metres, seconds, fuel used (0..1 of the tank).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Jump {
    pub m: f64,
    pub s: f64,
    #[serde(default)]
    pub fuel: f64,
}

/// A ship's drive, as learned: seconds = fixed + metres ÷ speed; fuel per Gm (None until known).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drive {
    pub speed: f64,
    pub fixed_s: f64,
    pub fuel_per_gm: Option<f64>,
    pub jumps: usize,
}

impl Drive {
    pub fn guess() -> Drive {
        Drive { speed: GUESS_SPEED, fixed_s: GUESS_FIXED_S, fuel_per_gm: None, jumps: 0 }
    }
    pub fn seconds(&self, m: f64) -> f64 {
        self.fixed_s + m / self.speed
    }
}

/// The drive from a ship's jumps: a straight-line fit of time against distance when the jumps
/// differ enough in length, else the fixed part guessed and the speed from them.
pub fn drive_from(jumps: &[Jump]) -> Drive {
    let js: Vec<&Jump> = jumps.iter().filter(|j| j.m > 1e6 && j.s > 1.0).collect();
    if js.is_empty() {
        return Drive::guess();
    }
    let n = js.len() as f64;
    let mx = js.iter().map(|j| j.m).sum::<f64>() / n;
    let my = js.iter().map(|j| j.s).sum::<f64>() / n;
    let sxx: f64 = js.iter().map(|j| (j.m - mx).powi(2)).sum();
    let sxy: f64 = js.iter().map(|j| (j.m - mx) * (j.s - my)).sum();
    let (mut fixed, mut speed) = (GUESS_FIXED_S.min(my * 0.5), 0.0);
    // Lengths at least 30% apart (relative spread) make a fit worth trusting.
    if js.len() >= 2 && sxx.sqrt() / mx > 0.3 && sxy > 0.0 {
        let slope = sxy / sxx;
        let a = my - slope * mx;
        if slope > 0.0 && (0.0..=180.0).contains(&a) {
            fixed = a;
            speed = 1.0 / slope;
        }
    }
    if speed <= 0.0 {
        let moving: f64 = js.iter().map(|j| (j.s - fixed).max(1.0)).sum();
        speed = js.iter().map(|j| j.m).sum::<f64>() / moving;
    }
    let fuel: Vec<f64> = js.iter().filter(|j| j.fuel > 0.0005).map(|j| j.fuel / (j.m / 1e9)).collect();
    let fuel_per_gm = (!fuel.is_empty()).then(|| fuel.iter().sum::<f64>() / fuel.len() as f64);
    Drive { speed, fixed_s: fixed, fuel_per_gm, jumps: js.len() }
}

/// What the app needs from the game, refreshed every tick.
#[derive(Clone, Debug, Default)]
pub struct Live {
    pub ship: String,
    /// Quantum fuel left, 0..1.
    pub qt_fuel: Option<f64>,
    pub contract_title: String,
    pub contract_place: String,
    pub contract_minutes: Option<f64>,
    /// "Commodity|destination|margin per SCU|profit full hold|distance Gm"
    pub routes: Vec<String>,
    pub here: String,
}

pub static LIVE: Mutex<Option<Live>> = Mutex::new(None);
#[cfg(not(test))]
static STATE: Mutex<Option<State>> = Mutex::new(None);
// Tests run side by side, each with a folder of its own: one of them loading its plan mustn't put
// away another's.
#[cfg(test)]
thread_local! {
    static STATE: Mutex<Option<State>> = const { Mutex::new(None) };
}

struct State {
    dir: PathBuf,
    plan: Plan,
    jumps: HashMap<String, Vec<Jump>>,
    /// The jump under way: (ship, metres at the start, fuel at the start, when).
    jumping: Option<(String, f64, Option<f64>, Instant)>,
    last_remaining: f64,
    /// The plan as it was before the last change by hand, to take that back.
    undo: Option<Plan>,
}

fn plan_file(dir: &Path) -> PathBuf {
    dir.join("plan.json")
}
fn jumps_file(dir: &Path) -> PathBuf {
    dir.join("qt_jumps.json")
}

fn with<R>(dir: &Path, f: impl FnOnce(&mut State) -> R) -> R {
    #[cfg(not(test))]
    return with_in(&STATE, dir, f);
    #[cfg(test)]
    STATE.with(|s| with_in(s, dir, f))
}

fn with_in<R>(state: &Mutex<Option<State>>, dir: &Path, f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = state.lock().expect("plan");
    if g.as_ref().is_none_or(|s| s.dir != dir) {
        let plan = std::fs::read(plan_file(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let jumps = std::fs::read(jumps_file(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        *g = Some(State { dir: dir.to_path_buf(), plan, jumps, jumping: None, last_remaining: 0.0, undo: None });
    }
    f(g.as_mut().expect("plan state"))
}

fn save_plan(s: &State) {
    if let Ok(b) = serde_json::to_vec_pretty(&s.plan) {
        let _ = std::fs::write(plan_file(&s.dir), b);
    }
}

fn str_of(snap: &Snapshot, i: u16) -> String {
    match snap.get(i) {
        Value::Str(s) => s.clone(),
        _ => String::new(),
    }
}
fn f_of(snap: &Snapshot, i: u16) -> Option<f64> {
    match snap.get(i) {
        Value::F32(v) if v.is_finite() => Some(*v as f64),
        _ => None,
    }
}

/// The ship you're in, or were in last (kept over a restart), for what's asked about it on foot.
static LAST_SHIP: Mutex<Option<String>> = Mutex::new(None);

fn note_ship(dir: &Path, ship: &str) {
    let mut g = LAST_SHIP.lock().expect("last ship");
    let f = dir.join("last_ship.txt");
    let last = g.get_or_insert_with(|| std::fs::read_to_string(&f).unwrap_or_default());
    if !ship.is_empty() && last != ship {
        ship.clone_into(last);
        let _ = std::fs::write(f, ship);
    }
}

pub fn last_ship() -> String {
    LAST_SHIP.lock().expect("last ship").clone().unwrap_or_default()
}

/// Every tick: learns from jumps, keeps what the app shows up to date, and moves a running route
/// on when Navigation says you've arrived. `arrived_at` is the destination you're at, if any.
/// What happened when you reached a stop comes back, with Navigation's next destination in it.
pub fn tick(dir: &Path, live: &Snapshot, snap: &Snapshot, arrived_at: Option<&str>) -> Option<Reached> {
    let ship = str_of(live, id::VEH_NAME);
    let qt_fuel = f_of(live, id::QT_FUEL).or_else(|| f_of(snap, id::QT_FUEL));
    let state = match live.get(id::QT_STATE) {
        Value::U8(v) => *v,
        _ => 0,
    };
    let remaining = f_of(live, id::QT_REMAINING);
    let minutes = match snap.get(id::CONTRACT_INFO) {
        Value::Str(s) => s.split('|').nth(2).and_then(|m| m.trim().parse::<f64>().ok()).filter(|m| *m > 0.0),
        _ => None,
    };
    let routes: Vec<String> = (0..6u16).map(|k| str_of(snap, id::ROUTE0 + k)).filter(|r| !r.is_empty()).collect();
    note_ship(dir, &ship);
    *LIVE.lock().expect("plan live") = Some(Live {
        ship: ship.clone(),
        qt_fuel,
        contract_title: str_of(snap, id::CONTRACT_TITLE),
        contract_place: str_of(snap, id::MSN_PLACE),
        contract_minutes: minutes,
        routes,
        here: crate::navigator::here_place().map(|(_, name)| name).unwrap_or_default(),
    });
    with(dir, |s| {
        // A jump: from the moment quantum travel starts until it stops.
        match (state, &s.jumping) {
            (4, None) => {
                if let (Some(m), false) = (remaining, ship.is_empty()) {
                    if m > 1e6 {
                        s.jumping = Some((ship.clone(), m, qt_fuel, Instant::now()));
                    }
                }
            }
            (4, Some(_)) => {}
            (_, Some((who, m0, f0, t0))) => {
                // Counted only when it ran to the end (not cut short far from the destination).
                if s.last_remaining < m0 * 0.05 + 50_000.0 {
                    let secs = t0.elapsed().as_secs_f64();
                    let fuel = match (f0, qt_fuel) {
                        (Some(a), Some(b)) if *a > b => *a - b,
                        _ => 0.0,
                    };
                    let list = s.jumps.entry(who.clone()).or_default();
                    list.push(Jump { m: *m0, s: secs, fuel });
                    if list.len() > KEEP_JUMPS {
                        list.remove(0);
                    }
                    tracing::info!("quantum jump learned for {who}: {:.1} Gm in {secs:.0} s, fuel {:.1}%", m0 / 1e9, fuel * 100.0);
                    if let Ok(b) = serde_json::to_vec(&s.jumps) {
                        let _ = std::fs::write(jumps_file(&s.dir), b);
                    }
                }
                s.jumping = None;
            }
            _ => {}
        }
        if let Some(m) = remaining {
            s.last_remaining = m;
        }
        // There by Navigation's reckoning. Or because the game says that's where you are: it knows
        // places StarMap doesn't have (Everus Harbor: Navigation leads to Hurston then, and getting
        // to Hurston isn't being there).
        let to = s.plan.active.and_then(|k| s.plan.stops.get(k)).filter(|x| !x.key.is_empty())?;
        let name = crate::navigator::squash(&to.name);
        let body = to.key.starts_with("body:");
        let itself = body && crate::navigator::place_pos(&to.key).is_none_or(|p| crate::navigator::squash(&p.0) == name);
        let named = !itself && name.len() > 4 && [id::LOC_PLACE, id::LOC_L5, id::LOC_L4, id::LOC_L3, id::LOC_L2].iter().any(|&i| crate::navigator::squash(&str_of(live, i)).starts_with(&name));
        let key = if named { to.key.clone() } else { arrived_at.filter(|_| !body || itself)?.to_owned() };
        let r = reach(&mut s.plan, &key)?;
        s.undo = None;
        save_plan(s);
        Some(r)
    })
}

/// A stop reached: what's ticked off, and where to next.
#[derive(Clone, Debug, PartialEq)]
pub struct Reached {
    pub at: Vec<Stop>,
    pub next: Option<Stop>,
    /// Stops passed over earlier and still open, once there's no next one.
    pub open: Vec<String>,
}

/// The running route: at the stop Navigation was taking you to, on to the next. Stops one after
/// the other at the same place are all reached at once, and so is one with no place (a refuel on
/// the way) before it.
fn reach(p: &mut Plan, arrived_at: &str) -> Option<Reached> {
    let i = p.active?;
    let name = p.stops.get(i)?.name.clone();
    if p.stops.get(i)?.key != arrived_at || arrived_at.is_empty() {
        return None;
    }
    let from = (0..i).rev().take_while(|&k| p.stops[k].key.is_empty() && !p.stops[k].done).last().unwrap_or(i);
    let to = (i + 1..p.stops.len()).take_while(|&k| p.stops[k].key == arrived_at && (p.stops[k].name == name || !arrived_at.starts_with("body:"))).last().unwrap_or(i);
    let mut at = Vec::new();
    for s in &mut p.stops[from..=to] {
        if !s.done && !s.key.is_empty() {
            at.push(s.clone());
        }
        s.done = true;
    }
    p.active = (to + 1..p.stops.len()).find(|&k| p.goes(k));
    let open = if p.active.is_none() { p.stops.iter().filter(|s| !s.done).map(|s| s.name.clone()).collect() } else { Vec::new() };
    Some(Reached { at, next: p.active.map(|k| p.stops[k].clone()), open })
}

impl Plan {
    /// Whether the route can go to a stop: still open, and somewhere.
    pub fn goes(&self, k: usize) -> bool {
        self.stops.get(k).is_some_and(|s| !s.done && !s.key.is_empty())
    }
    /// The first stop to go to from `from` on, else one left open before it.
    pub fn first(&self, from: usize) -> Option<usize> {
        (from..self.stops.len()).chain(0..from.min(self.stops.len())).find(|&k| self.goes(k))
    }
    /// The key Navigation should lead to.
    pub fn course(&self) -> Option<String> {
        self.active.and_then(|k| self.stops.get(k)).map(|s| s.key.clone()).filter(|k| !k.is_empty())
    }
}

/// The plan as it stands, and whether a change can be taken back.
pub fn now(dir: &Path) -> (Plan, bool) {
    with(dir, |s| (s.plan.clone(), s.undo.is_some()))
}

/// Changes the plan by hand (`f` says whether it did). What was there can be put back once.
/// Navigation's new destination comes back when the running route now leads elsewhere.
pub fn change(dir: &Path, f: impl FnOnce(&mut Plan) -> bool) -> (bool, Option<String>) {
    with(dir, |s| {
        let before = s.plan.clone();
        if !f(&mut s.plan) || s.plan == before {
            s.plan = before;
            return (false, None);
        }
        s.plan.stops.truncate(MOST);
        if s.plan.active.is_some_and(|k| !s.plan.goes(k)) {
            s.plan.active = s.plan.active.and_then(|k| (k..s.plan.stops.len()).find(|&k| s.plan.goes(k)));
        }
        let to = s.plan.course().filter(|k| before.course().as_ref() != Some(k));
        if before.stops != s.plan.stops {
            s.undo = Some(before);
        }
        save_plan(s);
        (true, to)
    })
}

/// Puts back what the last change by hand changed.
pub fn undo(dir: &Path) -> (bool, Option<String>) {
    with(dir, |s| {
        let Some(p) = s.undo.take() else { return (false, None) };
        let to = p.course().filter(|k| s.plan.course().as_ref() != Some(k));
        s.plan = p;
        save_plan(s);
        (true, to)
    })
}

pub fn drive_for(dir: &Path, ship: &str) -> Drive {
    let learned = with(dir, |s| s.jumps.get(ship).map(|j| drive_from(j)));
    match learned {
        Some(d) if d.jumps > 0 => d,
        _ => from_game_files(ship).unwrap_or_else(Drive::guess),
    }
}

/// Before any jump is timed: the ship's fitted quantum drive from the game's files (its top speed
/// and spool-up; the time to speed up and slow down is guessed). `jumps` stays 0.
fn from_game_files(ship: &str) -> Option<Drive> {
    let gd = crate::gamedata::current()?;
    let v = gd.vehicles.values().find(|v| !ship.is_empty() && v.name.eq_ignore_ascii_case(ship))?;
    let qd = v.slots.iter().filter_map(|(_, c)| gd.parts.get(c)).find(|p| p.kind == "QuantumDrive" && p.qd_speed > 0.0)?;
    // Most of a short jump is speeding up and slowing down: a rough 0.7 of top speed on average.
    Some(Drive { speed: qd.qd_speed * 0.7, fixed_s: qd.qd_spool + 15.0, fuel_per_gm: None, jumps: 0 })
}

/// Whether a ship's drive figures come from the game's files (no jump of yours timed yet).
pub fn from_files(dir: &Path, ship: &str) -> bool {
    let learned = with(dir, |s| s.jumps.get(ship).is_some_and(|j| !j.is_empty()));
    !learned && from_game_files(ship).is_some()
}

/// The stops, replaced whole. A running route stays with the stop it was going to, wherever that
/// is in the list now, or goes on to the one that took its place: that one's key, for Navigation.
pub fn set_stops(dir: &Path, stops: Vec<Stop>) -> Option<String> {
    change(dir, |p| {
        let same = |a: &Stop, b: &Stop| a.key == b.key && a.name == b.name;
        p.active = p.active.and_then(|k| {
            let was = p.stops.get(k)?;
            stops.iter().position(|s| same(s, was) && s.what == was.what && !s.done).or_else(|| stops.iter().position(|s| same(s, was) && !s.done)).or(Some(k))
        });
        p.stops = stops;
        true
    })
    .1
}

/// Starts the route at stop `from`, or the first one still open from there (or before it): its
/// key, for Navigation. With every stop ticked off it all starts over.
pub fn start(dir: &Path, from: usize) -> Option<String> {
    with(dir, |s| {
        if s.plan.first(from).is_none() {
            for x in &mut s.plan.stops {
                x.done = false;
            }
        }
        s.plan.active = Some(s.plan.first(from)?);
        save_plan(s);
        s.plan.course()
    })
}

/// A trade run is at this stop now: the ones before it are behind you, the rest still to come.
pub fn run_to(dir: &Path, stop: usize) -> Option<String> {
    with(dir, |s| {
        for (i, x) in s.plan.stops.iter_mut().enumerate() {
            x.done = i < stop;
        }
        s.plan.active = (stop..s.plan.stops.len()).find(|&k| s.plan.goes(k));
        s.undo = None;
        save_plan(s);
        s.plan.course()
    })
}

pub fn stop_route(dir: &Path) {
    with(dir, |s| {
        s.plan.active = None;
        save_plan(s);
    })
}

/// Where something is: its system, metres from that system's star, and its radius (a planet's).
pub type Spot = (String, [f64; 3], f64);

/// How far two are from each other; None in different systems.
pub fn apart(a: &Spot, b: &Spot) -> Option<f64> {
    a.0.eq_ignore_ascii_case(&b.0).then(|| (crate::navcore::dist(a.1, b.1) - a.2 - b.2).max(0.0))
}

/// One leg: seconds, share of the tank, and whether it's a jump. Close by it's flown, not jumped;
/// round a planet that's a climb and a short hop where flying would take longer.
fn leg(d: f64, drive: &Drive) -> (f64, Option<f64>, bool) {
    if d < 3e3 {
        (0.0, Some(0.0), false)
    } else if d < 2e6 {
        ((d / 600.0 + 60.0).min(drive.seconds(d) + 120.0), Some(0.0), false)
    } else {
        (drive.seconds(d), drive.fuel_per_gm.map(|f| f * d / 1e9), true)
    }
}

/// The ship the times are for: the one you're in, else the last one.
fn ship_now(live: &Live) -> String {
    if live.ship.is_empty() { last_ship() } else { live.ship.clone() }
}

/// The plan worked out: each stop, the leg to it (distance, time, fuel), when you'd get there,
/// what's left of the evening, and a refuel warning. `pos` gives a place's spot, `me` is where you
/// are: the first leg starts there. What's ticked off no longer counts.
pub fn worked(dir: &Path, pos: &dyn Fn(&str) -> Option<Spot>, me: Option<Spot>) -> J {
    let live = LIVE.lock().expect("plan live").clone().unwrap_or_default();
    let ship = ship_now(&live);
    let drive = drive_for(dir, &ship);
    let (plan, undo) = now(dir);
    let mut rows = Vec::new();
    let mut prev = me;
    let (mut total_s, mut total_fuel, mut profit) = (0.0, 0.0, 0.0);
    let mut fuel_known = drive.fuel_per_gm.is_some();
    let mut untimed = false;
    let mut tank = live.qt_fuel;
    let mut short_at: Option<usize> = None;
    for (i, st) in plan.stops.iter().enumerate() {
        let here = if st.key.is_empty() { None } else { pos(&st.key) };
        let found = here.is_some() || st.key.is_empty();
        let mut way = json!(null);
        // (Passed over while the route is on: open, but no part of the way.)
        let counts = !st.done && plan.active.is_none_or(|a| i >= a);
        if counts {
            if let (Some(a), Some(b)) = (&prev, &here) {
                if let Some(d) = apart(a, b) {
                    let (secs, fuel, jump) = leg(d, &drive);
                    total_s += secs;
                    if let Some(f) = fuel {
                        total_fuel += f;
                        tank = tank.map(|t| t - f);
                    }
                    if short_at.is_none() && fuel_known && tank.is_some_and(|t| t < 0.0) {
                        short_at = Some(i);
                    }
                    way = json!({"m": d, "dist": crate::navcore::fmt_dist(d), "s": secs, "fuel": fuel, "jump": jump, "here": d < 3e3});
                } else {
                    // Another system: through a jump point, which StarScreen can't time.
                    way = json!({"other_system": true, "to": b.0});
                    fuel_known = false;
                    untimed = true;
                }
            }
            if st.refuels() {
                tank = tank.map(|_| 1.0);
            }
        }
        let at_s = (counts && !untimed && prev.is_some()).then_some(total_s);
        if counts {
            total_s += st.stay_min.max(0.0) * 60.0;
            if here.is_some() {
                prev = here;
            }
        }
        profit += st.profit;
        rows.push(json!({"stop": st, "leg": way, "found": found, "active": plan.active == Some(i), "at_s": at_s}));
    }
    json!({
        "rows": rows,
        "total_s": total_s,
        "untimed": untimed,
        "fuel_used": if fuel_known { Some(total_fuel) } else { None },
        "fuel_now": live.qt_fuel,
        "refuel_before": short_at,
        "profit": profit,
        "ship": ship,
        "drive": {"jumps": drive.jumps, "speed": drive.speed, "fixed_s": drive.fixed_s, "fuel_per_gm": drive.fuel_per_gm, "files": from_files(dir, &ship)},
        "running": plan.active.is_some(),
        "undo": undo,
        "suggest": {
            "contract": if live.contract_title.is_empty() { J::Null } else { json!({"title": live.contract_title, "place": live.contract_place, "minutes": live.contract_minutes}) },
            "routes": live.routes,
            "here": live.here,
        },
    })
}

/// Puts the open stops in the order that takes the least time from where you are (from the first
/// stop when that isn't known). A stop with no place stays right after the one before it. Gives
/// the seconds saved; None when they're already in the best order, or there's nothing to choose.
pub fn best_order(dir: &Path, pos: &dyn Fn(&str) -> Option<Spot>, me: Option<Spot>) -> (Option<f64>, Option<String>) {
    let live = LIVE.lock().expect("plan live").clone().unwrap_or_default();
    let drive = drive_for(dir, &ship_now(&live));
    let mut saved = None;
    let (_, to) = change(dir, |p| {
        let running = p.active.is_some();
        let (done, open): (Vec<Stop>, Vec<Stop>) = p.stops.iter().cloned().partition(|s| s.done);
        // Each place, with what hangs on it.
        let mut lead = Vec::new();
        let mut units: Vec<(Spot, Vec<Stop>)> = Vec::new();
        for s in open {
            match (pos(&s.key).filter(|_| !s.key.is_empty()), units.last_mut()) {
                (Some(at), _) => units.push((at, vec![s])),
                (None, Some(u)) => u.1.push(s),
                (None, None) => lead.push(s),
            }
        }
        let cost = |a: &Spot, b: &Spot| apart(a, b).map_or(GATE_S, |d| leg(d, &drive).0);
        let n = units.len();
        let first: Vec<f64> = units.iter().map(|u| me.as_ref().map_or(0.0, |m| cost(m, &u.0))).collect();
        let c: Vec<Vec<f64>> = units.iter().map(|a| units.iter().map(|b| cost(&a.0, &b.0)).collect()).collect();
        let whole = |o: &[usize]| o.first().map_or(0.0, |&k| first[k]) + o.windows(2).map(|w| c[w[0]][w[1]]).sum::<f64>();
        let as_is: Vec<usize> = (0..n).collect();
        // (With nowhere to start from, the first stop is where it starts.)
        let fixed = usize::from(me.is_none());
        let best = shortest(&as_is, fixed, &whole);
        let gain = whole(&as_is) - whole(&best);
        if n < 2 || gain < 1.0 {
            return false;
        }
        saved = Some(gain);
        p.stops = done.into_iter().chain(lead).chain(best.iter().flat_map(|&k| units[k].1.clone())).collect();
        p.active = if running { p.first(0) } else { None };
        true
    });
    (saved, to)
}

/// The shortest order: every one tried for up to eight stops; more are improved step by step by
/// turning a stretch round or moving a stop, until nothing helps.
fn shortest(start: &[usize], fixed: usize, whole: &dyn Fn(&[usize]) -> f64) -> Vec<usize> {
    let mut best = start.to_vec();
    let mut len = whole(&best);
    if start.len() <= 8 {
        fn all(o: &mut Vec<usize>, k: usize, whole: &dyn Fn(&[usize]) -> f64, best: &mut Vec<usize>, len: &mut f64) {
            if k >= o.len() {
                let l = whole(o);
                if l < *len - 1e-6 {
                    *len = l;
                    best.clone_from(o);
                }
                return;
            }
            for i in k..o.len() {
                o.swap(k, i);
                all(o, k + 1, whole, best, len);
                o.swap(k, i);
            }
        }
        all(&mut start.to_vec(), fixed, whole, &mut best, &mut len);
        return best;
    }
    for _ in 0..200 {
        let mut found = false;
        for i in fixed..best.len() {
            for j in fixed..best.len() {
                let mut turned = best.clone();
                if i < j {
                    turned[i..=j].reverse();
                }
                let mut moved = best.clone();
                let x = moved.remove(i);
                moved.insert(j, x);
                for o in [turned, moved] {
                    let l = whole(&o);
                    if l < len - 1e-6 {
                        (best, len, found) = (o, l, true);
                    }
                }
            }
        }
        if !found {
            break;
        }
    }
    best
}

/// The plan is one for the whole program: tests that change it take turns.
#[cfg(test)]
pub static LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_a_drive_from_jumps() {
        // 30 s fixed, 2e8 m/s: 10 Gm in 80 s, 40 Gm in 230 s.
        let js = [Jump { m: 10e9, s: 80.0, fuel: 0.02 }, Jump { m: 40e9, s: 230.0, fuel: 0.08 }];
        let d = drive_from(&js);
        assert!((d.speed - 2e8).abs() / 2e8 < 0.01, "{d:?}");
        assert!((d.fixed_s - 30.0).abs() < 1.0);
        assert!((d.fuel_per_gm.unwrap() - 0.002).abs() < 1e-6);
        // One jump: the fixed part is guessed, the speed comes from it.
        let one = drive_from(&js[..1]);
        assert!(one.speed > 1e8 && one.jumps == 1);
        assert_eq!(drive_from(&[]).jumps, 0);
    }

    fn stop(k: i64, name: &str) -> Stop {
        Stop { key: if k > 0 { format!("body:{k}") } else { String::new() }, name: name.into(), ..Default::default() }
    }

    #[test]
    fn a_stop_reached_is_ticked_off() {
        let mut p = Plan { stops: vec![stop(1, "A"), stop(0, "Any station with fuel"), stop(2, "B"), stop(2, "B"), stop(3, "C")], active: Some(0) };
        assert_eq!(reach(&mut p, "body:2"), None, "not where the route was going");
        let r = reach(&mut p, "body:1").unwrap();
        assert_eq!((r.at[0].name.as_str(), r.next.unwrap().name.as_str(), p.active), ("A", "B", Some(2)));
        // Two things at one place, and the refuel on the way there.
        let r = reach(&mut p, "body:2").unwrap();
        assert_eq!(r.at.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["B", "B"]);
        assert!(p.stops[1].done && p.active == Some(4));
        // The last one, with one opened again.
        p.stops[0].done = false;
        let r = reach(&mut p, "body:3").unwrap();
        assert_eq!((r.next, r.open), (None, vec!["A".to_owned()]));
        assert_eq!(p.first(4), Some(0));
    }

    #[test]
    fn the_shortest_order() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("ss-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Along a line, at 1 to 4 times 10 Gm; 9 is in Pyro.
        let pos = |k: &str| -> Option<Spot> {
            let n: f64 = k.strip_prefix("body:")?.parse().ok()?;
            Some((if n == 9.0 { "Pyro" } else { "Stanton" }.to_owned(), [n * 1e10, 0.0, 0.0], 0.0))
        };
        let me = || Some(("Stanton".to_owned(), [0.0; 3], 0.0));
        let names = || now(&dir).0.stops.iter().map(|s| s.name.clone()).collect::<Vec<_>>().join("");
        let mut done = stop(3, "x");
        done.done = true;
        set_stops(&dir, vec![done, stop(9, "P"), stop(4, "D"), stop(1, "A"), stop(0, "f"), stop(2, "B")]);
        assert_eq!(start(&dir, 0).as_deref(), Some("body:9"));
        let (saved, to) = best_order(&dir, &pos, me());
        assert!(saved.unwrap() > 60.0, "{saved:?}");
        // What's done stays, the fuel stop goes with A, the other system comes last.
        assert_eq!((names().as_str(), to.as_deref()), ("xAfBDP", Some("body:1")));
        assert_eq!(best_order(&dir, &pos, me()).0, None);
        assert_eq!(undo(&dir), (true, Some("body:9".into())));
        assert_eq!(names(), "xPDAfB");
        assert!(!undo(&dir).0);
        // Without a position the first stop stays first; ten stops are put right as well.
        set_stops(&dir, vec![stop(3, "C"), stop(8, "H"), stop(4, "D"), stop(7, "G"), stop(5, "E"), stop(12, "L"), stop(6, "F"), stop(11, "K"), stop(10, "J"), stop(14, "N")]);
        best_order(&dir, &pos, None);
        assert_eq!(names(), "CDEFGHJKLN");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_running_route_keeps_its_stop() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("ss-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        set_stops(&dir, vec![stop(1, "A"), stop(2, "B"), stop(3, "C")]);
        start(&dir, 1);
        // Moved in the app: still going there. Taken away: on to the one after.
        assert_eq!(set_stops(&dir, vec![stop(2, "B"), stop(1, "A"), stop(3, "C")]), None);
        assert_eq!(now(&dir).0.active, Some(0));
        assert_eq!(set_stops(&dir, vec![stop(1, "A"), stop(3, "C")]).as_deref(), Some("body:1"));
        // Everything ticked off: starting goes round again. A trade run ticks off what's behind it.
        assert_eq!(run_to(&dir, 1).as_deref(), Some("body:3"));
        assert!(now(&dir).0.stops[0].done);
        change(&dir, |p| { p.stops[1].done = true; true });
        assert_eq!(now(&dir).0.active, None);
        assert_eq!(start(&dir, 0).as_deref(), Some("body:1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn works_out_legs_and_refuel() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("ss-plan-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        STATE.with(|s| *s.lock().unwrap() = None);
        let _ = std::fs::remove_file(plan_file(&dir));
        let _ = std::fs::remove_file(jumps_file(&dir));
        set_stops(&dir, vec![
            Stop { key: "body:1".into(), name: "A".into(), stay_min: 10.0, ..Default::default() },
            Stop { key: "body:2".into(), name: "B".into(), stay_min: 5.0, profit: 1000.0, ..Default::default() },
        ]);
        let pos = |k: &str| match k {
            "body:1" => Some(("Stanton".to_owned(), [0.0, 0.0, 0.0], 0.0)),
            "body:2" => Some(("Stanton".to_owned(), [15e9, 0.0, 0.0], 0.0)),
            _ => None,
        };
        let w = worked(&dir, &pos, None);
        assert_eq!(w["rows"].as_array().unwrap().len(), 2);
        // 15 min of stops + 30 s + 15e9 / 1.5e8 = 100 s.
        let t = w["total_s"].as_f64().unwrap();
        assert!((t - (900.0 + 130.0)).abs() < 1.0, "{t}");
        assert!(w["fuel_used"].is_null(), "no fuel figure before a jump has been timed");
        assert_eq!(w["profit"].as_f64(), Some(1000.0));
        // From where you are there's a leg to the first stop too; what's done no longer counts.
        let me = Some(("Stanton".to_owned(), [0.0, 30e9, 0.0], 0.0));
        let w = worked(&dir, &pos, me.clone());
        assert!((w["total_s"].as_f64().unwrap() - (900.0 + 130.0 + 230.0)).abs() < 1.0);
        assert!((w["rows"][1]["at_s"].as_f64().unwrap() - (230.0 + 600.0 + 130.0)).abs() < 1.0);
        change(&dir, |p| { p.stops[0].done = true; true });
        let w = worked(&dir, &pos, me.clone());
        assert!(w["rows"][0]["leg"].is_null() && w["rows"][1]["leg"]["m"].as_f64().unwrap() > 33e9);
        change(&dir, |p| { p.stops[0].done = false; true });
        // Skipped, the first is no part of the way either.
        start(&dir, 1);
        assert_eq!(worked(&dir, &pos, me.clone())["total_s"], w["total_s"]);
        stop_route(&dir);
        // The fuel: a tenth of a tank for 10 Gm. Too little for the second stop, until you refuel.
        with(&dir, |s| s.jumps.insert("Zeus".into(), vec![Jump { m: 10e9, s: 80.0, fuel: 0.1 }]));
        *LIVE.lock().unwrap() = Some(Live { ship: "Zeus".into(), qt_fuel: Some(0.4), ..Default::default() });
        assert_eq!(worked(&dir, &pos, me.clone())["refuel_before"].as_u64(), Some(1));
        change(&dir, |p| { p.stops[0].what = "Refuel".into(); true });
        assert!(worked(&dir, &pos, me)["refuel_before"].is_null());
        *LIVE.lock().unwrap() = None;
        assert_eq!(start(&dir, 0).as_deref(), Some("body:1"));
        STATE.with(|s| *s.lock().unwrap() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
