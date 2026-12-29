//! Trade routes with several stops: buy at the first, sell at the next and load up again there, so
//! the hold is never empty. From UEX's prices, stock and demand with your own newer prices in them
//! (tradelog.rs), your ship's hold and wallet, and the time between the stops. Boxes are fitted to
//! the ship's real cargo grids (boxes.rs).
//!
//! A route you start is a *run*: what to sell and buy at each stop, ticked off as the game's log
//! says you did it, on the TRADE page and in the app, with Navigation taking you from stop to stop.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};

use crate::boxes::{self, Grid};
use crate::fields_gen::id;
use crate::snapshot::Snapshot;
use crate::trade::{demand_of, num, text, wants, Market};
use crate::wire::Value;

/// Prices older than this aren't planned with.
const STALE_S: f64 = 30.0 * 86_400.0;
/// How many half-made routes are carried on at each step, and how many of those may end at one place.
const WIDTH: usize = 260;
const EACH: usize = 4;
const GOODS: usize = 3;

/// What you want of a route.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Ask {
    /// UEX's terminal to start at; None: the best place anywhere.
    pub from: Option<i64>,
    pub scu: u32,
    /// aUEC to spend; None: no limit.
    pub budget: Option<f64>,
    pub legs: usize,
    pub systems: Vec<String>,
    /// Rank by profit an hour (else by the whole profit).
    pub hourly: bool,
    /// Only routes that end where they start.
    pub round: bool,
    pub illegal: bool,
    /// Only routes that load up at `from` (else flying off empty to a better start counts too).
    pub loaded: bool,
}

impl Default for Ask {
    fn default() -> Self {
        Ask { from: None, scu: 0, budget: None, legs: 3, systems: vec!["Stanton".into()], hourly: true, round: false, illegal: false, loaded: false }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Load {
    pub name: String,
    pub scu: u32,
    /// aUEC a SCU, there and where it's going.
    pub buy: f64,
    pub sell: f64,
    /// Size and how many.
    pub boxes: Vec<(u32, u32)>,
    /// Nobody has reported how much of it they'll take there.
    #[serde(default)]
    pub unsure: bool,
}

/// From one terminal to the next, with what's carried (nothing: only to get to the first one).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Leg {
    pub from: i64,
    pub to: i64,
    pub loads: Vec<Load>,
    pub minutes: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Route {
    pub legs: Vec<Leg>,
    pub profit: f64,
    pub minutes: f64,
    /// The most money that's out at once.
    pub cost: f64,
}

impl Route {
    pub fn hourly(&self) -> f64 {
        self.profit / (self.minutes / 60.0).max(0.1)
    }
}

/// A terminal as the planner sees it.
struct Term {
    id: i64,
    system: String,
    pos: Option<[f64; 3]>,
    /// On a planet or moon: down through the air and up again.
    ground: bool,
    /// It loads your ship for you.
    auto: bool,
}

struct Offer {
    commodity: i64,
    price: f64,
    /// In SCU; 0: not known.
    amount: f64,
    sizes: Vec<u32>,
}

/// A good worth taking from one terminal to another.
struct Pick {
    commodity: i64,
    buy: f64,
    sell: f64,
    stock: f64,
    demand: f64,
    step: u32,
    sizes: Vec<u32>,
}

/// Seconds a ship takes in quantum over a distance, in metres.
pub type Drive<'a> = &'a dyn Fn(f64) -> f64;

fn minutes(a: &Term, b: &Term, drive: Drive) -> f64 {
    let ends = 3.0 + if a.ground { 2.0 } else { 0.0 } + if b.ground { 4.0 } else { 0.0 };
    if !a.system.eq_ignore_ascii_case(&b.system) {
        // Through a jump point: to it, through it, and on. Not timed by StarScreen yet.
        return 30.0 + ends;
    }
    match (a.pos, b.pos) {
        (Some(p), Some(q)) => {
            let d = crate::navcore::dist(p, q);
            ends + if d < 2e6 { d / 600.0 + 60.0 } else { drive(d) } / 60.0
        }
        _ => ends + 6.0,
    }
}

/// Loading and unloading a hold's worth: about ten seconds a box by hand; terminals that do it
/// for you take a few minutes whatever it is.
fn handling(scu: u32, largest: u32, auto: bool) -> f64 {
    let by_hand = 2.0 + f64::from(scu) / f64::from(largest.max(1)) / 6.0;
    if auto { by_hand.min(5.0) } else { by_hand }
}

struct World {
    terms: Vec<Term>,
    /// (from, to) -> what's worth taking, best first.
    picks: HashMap<(usize, usize), Vec<Pick>>,
    time: HashMap<(usize, usize), f64>,
}

fn world(m: &Market, ask: &Ask, largest: u32, drive: Drive, now_s: f64) -> World {
    let mut terms = Vec::new();
    for t in &m.terminals {
        let sys = text(t, "star_system_name");
        if !ask.systems.iter().any(|s| s.eq_ignore_ascii_case(sys)) || num(t, "is_available_live") == 0.0 {
            continue;
        }
        terms.push(Term {
            id: num(t, "id") as i64,
            system: sys.to_owned(),
            pos: placed(t),
            ground: num(t, "id_outpost") > 0.0 || num(t, "id_city") > 0.0 || num(t, "id_poi") > 0.0,
            auto: num(t, "is_auto_load") > 0.0,
        });
    }
    let at: HashMap<i64, usize> = terms.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
    let (mut sold, mut wanted): (Vec<Vec<Offer>>, HashMap<i64, Vec<(usize, Offer)>>) = (terms.iter().map(|_| Vec::new()).collect(), HashMap::new());
    for p in &m.prices {
        let Some(&i) = at.get(&(num(p, "id_terminal") as i64)) else { continue };
        let c = num(p, "id_commodity") as i64;
        if (!ask.illegal && m.illegal.contains(&c)) || now_s - num(p, "date_modified") > STALE_S {
            continue;
        }
        let sizes: Vec<u32> = boxes::sizes(text(p, "container_sizes")).into_iter().filter(|s| *s <= largest).collect();
        if sizes.is_empty() {
            continue;
        }
        let (buy, sell) = (num(p, "price_buy"), num(p, "price_sell"));
        if buy > 0.0 && num(p, "status_buy") as i64 != 1 {
            sold[i].push(Offer { commodity: c, price: buy, amount: num(p, "scu_buy"), sizes });
        } else if sell > 0.0 && wants(p) {
            wanted.entry(c).or_default().push((i, Offer { commodity: c, price: sell, amount: demand_of(p), sizes }));
        }
    }
    let mut picks: HashMap<(usize, usize), Vec<Pick>> = HashMap::new();
    for (a, list) in sold.iter().enumerate() {
        for o in list {
            for (b, w) in wanted.get(&o.commodity).into_iter().flatten() {
                if *b == a || w.price <= o.price {
                    continue;
                }
                let sizes: Vec<u32> = o.sizes.iter().filter(|s| w.sizes.contains(s)).copied().collect();
                let Some(step) = sizes.last().copied() else { continue };
                picks.entry((a, *b)).or_default().push(Pick { commodity: o.commodity, buy: o.price, sell: w.price, stock: o.amount, demand: w.amount, step, sizes });
            }
        }
    }
    let mut time = HashMap::new();
    for (k, v) in &mut picks {
        v.sort_by(|x, y| (y.sell - y.buy).total_cmp(&(x.sell - x.buy)));
        v.truncate(8);
        time.insert(*k, minutes(&terms[k.0], &terms[k.1], drive));
    }
    World { terms, picks, time }
}

#[derive(Clone, Default)]
struct Path_ {
    at: usize,
    start: usize,
    /// (from, to, goods: which pick and how much)
    legs: Vec<(usize, usize, Vec<(usize, u32)>)>,
    money: Option<f64>,
    profit: f64,
    minutes: f64,
    cost: f64,
    /// Taken off a shelf or sold to a terminal already: (terminal, commodity, buying) -> SCU.
    used: HashMap<(usize, i64, bool), f64>,
}

/// The best loads for a leg: the good with the most in it first, then others in the room left.
fn load_up(picks: &[Pick], a: usize, b: usize, scu: u32, money: Option<f64>, used: &HashMap<(usize, i64, bool), f64>) -> (Vec<(usize, u32)>, f64, f64) {
    let (mut room, mut money_left) = (scu, money);
    let (mut out, mut profit, mut cost) = (Vec::new(), 0.0, 0.0);
    for (i, p) in picks.iter().enumerate() {
        if room == 0 || out.len() == GOODS {
            break;
        }
        let mut n = f64::from(room);
        for (known, side) in [(p.stock, (a, p.commodity, true)), (p.demand, (b, p.commodity, false))] {
            if known > 0.0 {
                n = n.min(known - used.get(&side).copied().unwrap_or(0.0));
            } else if used.contains_key(&side) {
                n = 0.0;   // not known how much there is: not twice
            }
        }
        if let Some(m) = money_left {
            n = n.min(m / p.buy);
        }
        let n = (n.max(0.0) as u32) / p.step * p.step;
        if n == 0 {
            continue;
        }
        room -= n;
        profit += f64::from(n) * (p.sell - p.buy);
        cost += f64::from(n) * p.buy;
        money_left = money_left.map(|m| m - f64::from(n) * p.buy);
        out.push((i, n));
    }
    (out, profit, cost)
}

/// The best routes, best first, at most `top`, no two with the same stops.
pub fn best(m: &Market, ask: &Ask, hold: &Hold, drive: Drive, now_s: f64, top: usize) -> Vec<Route> {
    let (grids, largest) = (hold.grids.as_slice(), hold.largest);
    let w = world(m, ask, largest, drive, now_s);
    if ask.scu == 0 || w.terms.is_empty() {
        return Vec::new();
    }
    let mut out_of: HashMap<usize, Vec<usize>> = HashMap::new();
    for (a, b) in w.picks.keys() {
        out_of.entry(*a).or_default().push(*b);
    }
    out_of.values_mut().for_each(|v| v.sort_unstable());
    let from = ask.from.and_then(|f| w.terms.iter().position(|t| t.id == f));
    if ask.from.is_some() && from.is_none() {
        return Vec::new();
    }
    let mut paths: Vec<Path_> = Vec::new();
    for i in 0..w.terms.len() {
        if !out_of.contains_key(&i) {
            continue;
        }
        let mut p = Path_ { at: i, start: i, money: ask.budget, ..Default::default() };
        match from {
            Some(f) if f != i => {
                if ask.round || ask.loaded {
                    continue;
                }
                // Nothing worth taking from here, or better elsewhere: fly there empty first.
                p.minutes = minutes(&w.terms[f], &w.terms[i], drive);
                p.start = f;
                p.legs.push((f, i, Vec::new()));
            }
            _ => {}
        }
        paths.push(p);
    }
    let score = |p: &Path_| if ask.hourly { p.profit / (p.minutes / 60.0).max(0.1) } else { p.profit };
    let mut done: Vec<Path_> = Vec::new();
    for _ in 0..ask.legs.clamp(1, 6) {
        let mut next: Vec<Path_> = Vec::new();
        for p in &paths {
            for &b in out_of.get(&p.at).into_iter().flatten() {
                let picks = &w.picks[&(p.at, b)];
                let (loads, profit, cost) = load_up(picks, p.at, b, ask.scu, p.money, &p.used);
                if loads.is_empty() {
                    continue;
                }
                let mut q = p.clone();
                let scu: u32 = loads.iter().map(|l| l.1).sum();
                for (i, n) in &loads {
                    *q.used.entry((p.at, picks[*i].commodity, true)).or_default() += f64::from(*n);
                    *q.used.entry((b, picks[*i].commodity, false)).or_default() += f64::from(*n);
                }
                q.minutes += w.time[&(p.at, b)] + handling(scu, largest, w.terms[p.at].auto) + handling(scu, largest, w.terms[b].auto);
                // What has to be out of your own pocket: the cost less what the route made so far.
                q.cost = q.cost.max(cost - q.profit);
                q.profit += profit;
                q.money = q.money.map(|m| m + profit);
                q.legs.push((p.at, b, loads));
                q.at = b;
                next.push(q);
            }
        }
        next.sort_by(|a, b| score(b).total_cmp(&score(a)));
        done.extend(next.iter().filter(|p| !ask.round || p.at == p.start).take(60).cloned());
        let mut ends: HashMap<(usize, usize), usize> = HashMap::new();
        // A round trip has to get back to its start: enough of each start are carried on.
        next.retain(|p| {
            let n = ends.entry((p.at, if ask.round { p.start } else { 0 })).or_default();
            *n += 1;
            *n <= if ask.round { 1 } else { EACH }
        });
        next.truncate(if ask.round { WIDTH * 4 } else { WIDTH });
        paths = next;
    }
    done.sort_by(|a, b| score(b).total_cmp(&score(a)));
    let mut seen: HashSet<Vec<usize>> = HashSet::new();
    let mut out: Vec<Route> = Vec::new();
    for p in &done {
        // A round trip is the same one wherever you join it.
        let mut stops: Vec<usize> = p.legs.iter().map(|l| l.1).collect();
        if ask.round {
            stops.sort_unstable();
        }
        if !seen.insert(stops) {
            continue;
        }
        if let Some(r) = finish(p, &w, m, grids, ask) {
            out.push(r);
        }
        if out.len() >= top * 3 {
            break;
        }
    }
    let score = |r: &Route| if ask.hourly { r.hourly() } else { r.profit };
    out.sort_by(|a, b| score(b).total_cmp(&score(a)));
    out.truncate(top);
    out
}

/// A route with its boxes really packed: what doesn't go in the hold isn't bought.
fn finish(p: &Path_, w: &World, m: &Market, grids: &[Grid], _ask: &Ask) -> Option<Route> {
    let names: HashMap<i64, &str> = m.prices.iter().map(|x| (num(x, "id_commodity") as i64, text(x, "commodity_name"))).collect();
    let mut r = Route { minutes: p.minutes, ..Default::default() };
    for (a, b, loads) in &p.legs {
        let picks = w.picks.get(&(*a, *b));
        let packed = match picks {
            Some(picks) => boxes::pack(grids, &loads.iter().map(|(i, n)| (*n, picks[*i].sizes.clone())).collect::<Vec<_>>()),
            None => Vec::new(),
        };
        let mut leg = Leg { from: w.terms[*a].id, to: w.terms[*b].id, minutes: 0.0, loads: Vec::new() };
        let (mut cost, mut made) = (0.0, 0.0);
        for ((i, _), bx) in loads.iter().zip(packed) {
            let pick = &picks?[*i];
            let scu: u32 = bx.iter().map(|(s, n)| s * n).sum();
            if scu == 0 {
                continue;
            }
            cost += f64::from(scu) * pick.buy;
            made += f64::from(scu) * (pick.sell - pick.buy);
            leg.loads.push(Load { name: names.get(&pick.commodity).copied().unwrap_or("").to_owned(), scu, buy: pick.buy, sell: pick.sell, boxes: bx, unsure: pick.demand <= 0.0 });
        }
        if leg.loads.is_empty() && !loads.is_empty() {
            return None;
        }
        r.cost = r.cost.max(cost - r.profit);
        r.profit += made;
        leg.minutes = w.time.get(&(*a, *b)).copied().unwrap_or(0.0);
        r.legs.push(leg);
    }
    (r.profit > 0.0).then_some(r)
}

/// The same, remembered: looking 161 terminals up among thousands of places takes a while.
fn placed(t: &J) -> Option<[f64; 3]> {
    static SEEN: std::sync::LazyLock<Mutex<HashMap<i64, [f64; 3]>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
    let id = num(t, "id") as i64;
    if let Some(p) = SEEN.lock().expect("places").get(&id) {
        return Some(*p);
    }
    let p = place_of(t)?.1;
    if !cfg!(test) {
        SEEN.lock().expect("places").insert(id, p);
    }
    Some(p)
}

/// Where StarMap has a terminal: its key for Navigation, and its position.
pub fn place_of(t: &J) -> Option<(String, [f64; 3])> {
    let names: Vec<&str> = ["space_station_name", "outpost_name", "city_name", "displayname", "nickname", "name"].iter().map(|k| text(t, k)).filter(|n| !n.is_empty()).collect();
    crate::navigator::place_named(text(t, "star_system_name"), &names, &[text(t, "moon_name"), text(t, "planet_name")])
}

// ---- The run you're on ----

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Todo {
    pub sell: bool,
    pub name: String,
    pub scu: f64,
    /// aUEC a SCU as planned.
    pub price: f64,
    pub boxes: Vec<(u32, u32)>,
    pub done: f64,
    /// aUEC, really.
    #[serde(default)]
    pub money: f64,
    /// A sale nobody has reported the demand for.
    #[serde(default)]
    pub unsure: bool,
}

impl Todo {
    fn over(&self) -> bool {
        self.done + 0.01 >= self.scu
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    pub term: i64,
    pub name: String,
    pub key: String,
    pub todo: Vec<Todo>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub stops: Vec<Stop>,
    pub at: usize,
    /// Profit and minutes as planned.
    pub planned: f64,
    pub minutes: f64,
    #[serde(default)]
    pub over: bool,
}

impl Run {
    /// Earned less spent so far.
    pub fn made(&self) -> f64 {
        self.stops.iter().flat_map(|s| &s.todo).map(|t| if t.sell { t.money } else { -t.money }).sum()
    }
}

#[derive(Default)]
struct State {
    dir: PathBuf,
    run: Option<Run>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Your aUEC as the game last sent it (0: not known), for the app.
pub static WALLET: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
/// The routes last found, for "start it".
static LAST: Mutex<Vec<Route>> = Mutex::new(Vec::new());
/// Lines to say about the run.
pub static SAY: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn with<R>(dir: &Path, f: impl FnOnce(&mut Option<Run>) -> R) -> R {
    let mut g = STATE.lock().expect("run");
    if g.as_ref().is_none_or(|s| s.dir != dir) {
        let run = std::fs::read(dir.join("trade_run.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
        *g = Some(State { dir: dir.to_path_buf(), run });
    }
    let s = g.as_mut().expect("run");
    let before = s.run.clone();
    let r = f(&mut s.run);
    if s.run != before {
        let _ = std::fs::write(dir.join("trade_run.json"), serde_json::to_vec(&s.run).unwrap_or_default());
    }
    r
}

pub fn run(dir: &Path) -> Option<Run> {
    with(dir, |r| r.clone())
}

/// What there is to do at each stop of a route.
pub fn stops(r: &Route, m: &Market) -> Vec<Stop> {
    let mut out: Vec<Stop> = Vec::new();
    let stop = |id: i64| {
        let key = m.terminal(id).and_then(place_of).map(|p| p.0).unwrap_or_default();
        Stop { term: id, name: m.name_of(id), key, todo: Vec::new() }
    };
    for (i, l) in r.legs.iter().enumerate() {
        if i == 0 && !l.loads.is_empty() {
            out.push(stop(l.from));
        }
        for x in &l.loads {
            let t = Todo { sell: false, name: x.name.clone(), scu: f64::from(x.scu), price: x.buy, boxes: x.boxes.clone(), ..Default::default() };
            if let Some(s) = out.last_mut() {
                s.todo.push(t);
            }
        }
        let mut to = stop(l.to);
        to.todo.extend(l.loads.iter().map(|x| Todo { sell: true, name: x.name.clone(), scu: f64::from(x.scu), price: x.sell, boxes: x.boxes.clone(), unsure: x.unsure, ..Default::default() }));
        out.push(to);
    }
    out
}

/// "Sell 96 Gold; buy 64 Titanium (4×16)".
pub fn what(s: &Stop) -> String {
    s.todo
        .iter()
        .map(|t| {
            let b = if t.sell || t.boxes.is_empty() { String::new() } else { format!(" ({})", boxes::say(&t.boxes)) };
            format!("{} {:.0} {}{b}", if t.sell { "Sell" } else { "Buy" }, t.scu, t.name)
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Starts a route: the stops go to Navigation (through the evening planner), the run to the TRADE page.
pub fn start(dir: &Path, r: &Route) -> bool {
    let Some(stops) = crate::trade::market(|m| stops(r, m)).filter(|s| !s.is_empty()) else { return false };
    let profit = |s: &Stop| s.todo.iter().map(|t| if t.sell { t.scu * t.price } else { -t.scu * t.price }).sum::<f64>();
    crate::plan::stop_route(dir);
    crate::plan::set_stops(dir, stops.iter().map(|s| crate::plan::Stop { key: s.key.clone(), name: s.name.clone(), what: what(s), stay_min: 8.0, profit: profit(s), done: false }).collect());
    let here = crate::trade::here().map(|h| h.0);
    // Already at the first stop: Navigation goes for the one after.
    let first = usize::from(here == Some(stops[0].term));
    go(dir, first);
    with(dir, |run| *run = Some(Run { stops, at: 0, planned: r.profit, minutes: r.minutes, over: false }));
    true
}

fn go(dir: &Path, stop: usize) {
    if let Some(t) = crate::plan::run_to(dir, stop).and_then(|k| crate::navigator::Target::parse(&k)) {
        crate::navigator::APP_CMDS.lock().expect("nav cmds").push(crate::navigator::Cmd::Set(t));
    }
}

/// The route found last (the best of them), started.
pub fn start_last(dir: &Path, which: usize) -> bool {
    let r = LAST.lock().expect("routes").get(which).cloned();
    r.is_some_and(|r| start(dir, &r))
}

pub fn stop(dir: &Path) {
    if with(dir, |r| r.take()).is_some() {
        crate::plan::stop_route(dir);
    }
}

fn same(a: &str, b: &str) -> bool {
    let n = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    !a.is_empty() && n(a) == n(b)
}

/// Counts a trade towards the run. What's left to do here, or on to the next stop, is said.
pub fn dealt(dir: &Path, d: &crate::tradelog::Deal) {
    let mut say = None;
    let mut next = None;
    with(dir, |r| {
        let Some(r) = r.as_mut().filter(|r| !r.over) else { return };
        // The stop it's for: this one, or a later one if you went ahead. By terminal where it's known.
        let Some(i) = (r.at..r.stops.len()).find(|&i| (d.term == 0 || r.stops[i].term == d.term) && r.stops[i].todo.iter().any(|t| t.sell == d.sell && same(&t.name, &d.name))) else { return };
        r.at = i;
        let s = &mut r.stops[i];
        let k = s.todo.iter().position(|t| t.sell == d.sell && same(&t.name, &d.name)).unwrap_or(0);
        let t = &mut s.todo[k];
        // A sale whose SCU isn't known: taken as the rest of it.
        t.done += if d.scu > 0.0 { d.scu } else { (t.scu - t.done).max(0.0) };
        t.money += d.total;
        let (name, over) = (t.name.clone(), t.over());
        if !d.sell && over {
            // More or less than planned of it: that's what there is to sell later.
            let got = t.done;
            if let Some(later) = r.stops[i + 1..].iter_mut().flat_map(|s| &mut s.todo).find(|x| x.sell && x.name == name) {
                later.scu = got;
            }
        }
        let s = &r.stops[i];
        let left: Vec<&Todo> = s.todo.iter().filter(|t| !t.over()).collect();
        if left.is_empty() {
            if i + 1 < r.stops.len() {
                r.at = i + 1;
                next = Some((r.at, r.stops[r.at].name.clone()));
                say = Some(format!("That's everything here. Next stop, {}.", r.stops[r.at].name));
            } else {
                r.over = true;
                say = Some(format!("That's the trade run done: {} aUEC made.", crate::logbook::group(r.made().round() as i64)));
            }
        } else if over {
            let l = left[0];
            say = Some(format!("Now {} {:.0} {}.", if l.sell { "sell" } else { "buy" }, l.scu - l.done, l.name));
        }
    });
    if let Some((n, _)) = next {
        go(dir, n);
    }
    if let Some(s) = say {
        SAY.lock().expect("run say").push(s);
    }
}

/// A trade the game turned down after all.
pub fn undealt(dir: &Path, d: &crate::tradelog::Deal) {
    let back = with(dir, |r| {
        let r = r.as_mut()?;
        let i = (0..r.stops.len()).rev().find(|&i| r.stops[i].todo.iter().any(|t| t.sell == d.sell && same(&t.name, &d.name) && t.done > 0.0))?;
        let t = r.stops[i].todo.iter_mut().find(|t| t.sell == d.sell && same(&t.name, &d.name))?;
        t.done = (t.done - if d.scu > 0.0 { d.scu } else { t.scu }).max(0.0);
        t.money = (t.money - d.total).max(0.0);
        r.over = false;
        let moved = r.at != i;
        r.at = i;
        moved.then_some(i)
    });
    if let Some(i) = back {
        go(dir, i);
    }
}

/// Done with less than planned here (sold out, or no room): what you have is what gets sold.
pub fn enough(dir: &Path) {
    let next = with(dir, |r| {
        let r = r.as_mut()?;
        let i = r.at;
        let bought: Vec<(String, f64)> = r.stops.get(i)?.todo.iter().filter(|t| !t.sell).map(|t| (t.name.clone(), t.done)).collect();
        for (name, got) in bought {
            for s in &mut r.stops[i + 1..] {
                if let Some(k) = s.todo.iter().position(|x| x.sell && x.name == name) {
                    if got <= 0.0 { s.todo.remove(k); } else { s.todo[k].scu = got; }
                    break;
                }
            }
        }
        if i + 1 < r.stops.len() {
            r.at = i + 1;
            Some(r.at)
        } else {
            r.over = true;
            None
        }
    });
    if let Some(n) = next {
        go(dir, n);
    }
}

/// You're at a later stop's terminal: what's left behind stays behind.
fn catch_up(dir: &Path) {
    let Some((here, _)) = crate::trade::here() else { return };
    for _ in 0..12 {
        let behind = run(dir).is_some_and(|r| !r.over && r.stops.get(r.at).is_some_and(|s| s.term != here) && r.stops[r.at + 1..].iter().any(|s| s.term == here));
        // Only once something was done where you were, or it was flown past: never skips the start.
        if !behind || !run(dir).is_some_and(|r| r.at > 0 || r.stops[0].todo.iter().any(|t| t.done > 0.0)) {
            return;
        }
        enough(dir);
    }
}

/// The panels' TRADE page: where the run is, and what there is to do there.
pub fn publish(dir: &Path, snap: &mut Snapshot) {
    catch_up(dir);
    if let Value::I64(n) = snap.get(id::UEC) {
        WALLET.store(*n, std::sync::atomic::Ordering::Relaxed);
    }
    let r = run(dir);
    let cut = |s: String| crate::wire::truncate_utf8(&s, 63).to_owned();
    snap.put(id::RUN_STOP, r.as_ref().and_then(|r| {
        let s = r.stops.get(r.at)?;
        // "2|4|made so far|0 or 1 (over)|Everus Harbor"
        Some(Value::Str(cut(format!("{}|{}|{:.0}|{}|{}", r.at + 1, r.stops.len(), r.made(), u8::from(r.over), s.name.replace('|', "/")))))
    }).unwrap_or(Value::Absent));
    for (i, f) in [id::RUN_DO0, id::RUN_DO1, id::RUN_DO2, id::RUN_DO3, id::RUN_DO4, id::RUN_DO5].into_iter().enumerate() {
        let v = r.as_ref().filter(|r| !r.over).and_then(|r| r.stops.get(r.at)).and_then(|s| s.todo.get(i)).map(|t| {
            cut(format!("{}|{}|{:.0}|{:.0}|{}", if t.sell { 'S' } else { 'B' }, crate::trade::fit_name(&t.name, 26).replace('|', "/"), t.scu, t.done, boxes::say(&t.boxes).replace('×', "x")))
        });
        snap.put(f, v.map_or(Value::Absent, Value::Str));
    }
}

fn now_s() -> f64 {
    chrono::Utc::now().timestamp() as f64
}

/// What a ship holds. Without grids the largest box is all that's known.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hold {
    pub scu: u32,
    pub grids: Vec<Grid>,
    pub largest: u32,
}

impl Hold {
    pub fn of(grids: Vec<Grid>) -> Hold {
        Hold { scu: boxes::volume(&grids), largest: boxes::largest(&grids), grids }
    }
    /// The grids in the game's files, when they add up to what UEX says the ship carries. Some ships
    /// keep part of their hold elsewhere in the files (the Constellation Taurus): then UEX's size and
    /// largest box, without grids.
    fn checked(grids: Vec<Grid>, uex: Option<(u32, &str)>) -> Hold {
        match uex {
            Some((scu, sizes)) if boxes::volume(&grids) != scu => Hold { scu, largest: boxes::sizes(sizes).first().copied().unwrap_or(32), grids: Vec::new() },
            _ => Hold::of(grids),
        }
    }
}

/// UEX's entry for a ship by the game's name for it: the longest name that ends it ("Hull A" in
/// "MISC Hull A").
fn in_uex<'a>(ships: &'a [(String, String, u32, String)], name: &str) -> Option<&'a (String, String, u32, String)> {
    let n = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let k = n(name);
    ships.iter().filter(|s| n(&s.1) == k || (n(&s.0).len() > 2 && k.ends_with(&n(&s.0)))).max_by_key(|s| s.0.len())
}

/// A ship's hold by the name the game gives it.
pub fn hold_of(ship: &str) -> Hold {
    if ship.is_empty() {
        return Hold { largest: 32, ..Default::default() };
    }
    let grids = crate::gamedata::current().and_then(|g| g.vehicles.values().find(|v| v.name.eq_ignore_ascii_case(ship) && !v.grids.is_empty()).map(|v| v.grids.clone())).unwrap_or_default();
    crate::trade::market(|m| Hold::checked(grids.clone(), in_uex(&m.ships, ship).map(|s| (s.2, s.3.as_str())))).unwrap_or_else(|| Hold::of(grids))
}

/// Every ship with a hold, for the app's list: (name, SCU).
pub fn ships() -> Vec<(String, u32)> {
    let names: Vec<(String, Vec<Grid>)> = crate::gamedata::current().map(|g| g.vehicles.values().filter(|v| !v.name.is_empty()).map(|v| (v.name.clone(), v.grids.clone())).collect()).unwrap_or_default();
    let mut v: Vec<(String, u32)> = crate::trade::market(|m| {
        if names.is_empty() {
            // The game's files aren't read (yet): UEX's own list.
            return m.ships.iter().map(|s| (s.1.clone(), s.2)).collect();
        }
        names.into_iter().map(|(n, g)| { let h = Hold::checked(g, in_uex(&m.ships, &n).map(|s| (s.2, s.3.as_str()))); (n, h.scu) }).filter(|x| x.1 > 0).collect()
    })
    .unwrap_or_default();
    v.sort();
    v.dedup_by(|a, b| a.0 == b.0);
    v
}

/// Finds routes and keeps them for "start it".
pub fn find(dir: &Path, ask: &Ask, ship: &str) -> Option<Vec<Route>> {
    let mut hold = hold_of(ship);
    let ask = Ask { scu: if ask.scu == 0 { hold.scu } else { ask.scu }, ..ask.clone() };
    // Less than the whole hold asked for is fine; more than it has isn't there.
    if hold.scu < ask.scu {
        hold.grids.clear();
    }
    let d = crate::plan::drive_for(dir, ship);
    let r = crate::trade::market(|m| best(m, &ask, &hold, &|x| d.seconds(x), now_s(), 6))?;
    LAST.lock().expect("routes").clone_from(&r);
    Some(r)
}

/// For the app: routes with their stops written out.
pub fn shown(routes: &[Route]) -> J {
    crate::trade::market(|m| {
        J::Array(
            routes
                .iter()
                .map(|r| json!({"profit": r.profit, "minutes": r.minutes, "hourly": r.hourly(), "cost": r.cost, "stops": stops(r, m).iter().map(|s| json!({"name": s.name, "todo": s.todo, "found": !s.key.is_empty()})).collect::<Vec<_>>(), "empty": r.legs.first().filter(|l| l.loads.is_empty()).map(|l| m.name_of(l.from))}))
                .collect(),
        )
    })
    .unwrap_or(J::Null)
}

/// Where a trade route asked for should start.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Want {
    /// UEX's terminal, when a place was named.
    pub from: Option<i64>,
    /// The best anywhere in a system ("" for the one you're in), not from one place.
    pub system: Option<&'static str>,
}

/// When a trade route was last asked for: "what about from Area18?" is about that.
static ASKED: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// "What would be a good trade route", "any profitable runs from Area 18", "best runs in the system"
/// (folded). Not one about a commodity by name: that's for the market questions.
pub fn asked(t: &str) -> Option<Want> {
    let has = |ws: &[&str]| ws.iter().any(|w| t.contains(w));
    if has(&["how does", "how do ", "what is a trade", "what's a trade", "popular", " made", "did i", "what's next", "next stop"]) || ["start ", "stop ", "cancel ", "skip ", "next "].iter().any(|w| t.starts_with(w)) {
        return None;
    }
    let about = has(&["trade route", "trade run", "trading route", "trading run", "cargo route", "cargo run", "hauling route", "profitable route", "profitable run", "profitable trade", "best run", "best route", "what should i trade", "what should i haul", "what to haul", "what can i trade", "what to trade", "something to haul", "something to trade"]);
    let mut last = ASKED.lock().expect("asked");
    let after = last.is_some_and(|i| i.elapsed() < std::time::Duration::from_secs(120)) && ["what about", "how about", "and ", "from ", "are you sure", "is there"].iter().any(|w| t.starts_with(w));
    if !about && !after {
        return None;
    }
    let squash = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let hay = squash(t);
    let (from, commodity) = crate::trade::market(|m| {
        let mut best: Option<(usize, i64)> = None;
        for x in m.terminals.iter().filter(|x| num(x, "is_available_live") > 0.0) {
            for k in ["displayname", "nickname", "city_name", "space_station_name", "outpost_name"] {
                let n = squash(text(x, k));
                if n.len() >= 5 && hay.contains(&n) && best.is_none_or(|b| n.len() > b.0) {
                    best = Some((n.len(), num(x, "id") as i64));
                }
            }
        }
        let words = format!(" {t} ");
        let good = m.prices.iter().any(|p| { let n = text(p, "commodity_name").to_lowercase(); n.len() > 2 && words.contains(&format!(" {n} ")) });
        (best.map(|b| b.1), good)
    })
    .unwrap_or_default();
    if commodity || (!about && from.is_none()) {
        return None;
    }
    let named = ["stanton", "pyro", "nyx"].into_iter().find(|s| t.split_whitespace().any(|w| w == *s)).map(|s| match s { "stanton" => "Stanton", "pyro" => "Pyro", _ => "Nyx" });
    let system = if from.is_some() { None } else { named.or(has(&["system", "anywhere", "best runs", "best trade runs", "best trade routes", "best routes", "profitable runs", "profitable routes", "profitable trade runs", "profitable trade routes", "most profitable"]).then_some("")) };
    // (Named after "from here" it's here all the same.)
    let system = system.filter(|_| !has(&["from here", "around here"]));
    *last = Some(std::time::Instant::now());
    Some(Want { from, system })
}

fn wallet(snap: &Snapshot) -> Option<f64> {
    match snap.get(id::UEC) {
        Value::I64(n) if *n > 0 => Some(*n as f64),
        _ => None,
    }
}

/// The star system you're in, by the game or Navigation.
pub fn system_now(snap: &Snapshot) -> String {
    match snap.get(id::LOC_SYSTEM) {
        Value::Str(s) if !s.is_empty() => s.clone(),
        _ => {
            let s = crate::navigator::VIEW.lock().expect("nav view").system.clone();
            if s.is_empty() { "Stanton".into() } else { s }
        }
    }
}

/// The ship the goods go in and its hold: the one you're in, else the last with one.
fn hauler(snap: &Snapshot) -> (String, u32) {
    let name = match snap.get(id::TRD_HOLD_SHIP) {
        Value::Str(s) if !s.is_empty() => s.split('|').next().unwrap_or("").to_owned(),
        _ => crate::plan::last_ship(),
    };
    let scu = match snap.get(id::CARGO_SCU) {
        Value::I32(n) if *n > 0 => *n as u32,
        _ => hold_of(&name).scu,
    };
    (name, scu)
}

/// "Plan me a trade route": from where you are.
pub fn spoken(dir: &Path, snap: &Snapshot) -> String {
    spoken_from(dir, snap, Want::default())
}

/// A trade route from where you are, from a place you named, or the best runs in a system; for the
/// ship you were last in and what's in your wallet.
pub fn spoken_from(dir: &Path, snap: &Snapshot, want: Want) -> String {
    if crate::trade::market(|_| ()).is_none() {
        return "I don't have any market prices. Switch on trade prices in the app's options, and give it a minute.".into();
    }
    let (ship, scu) = hauler(snap);
    if scu == 0 {
        return "I don't know your ship's hold yet. Sit in the ship you're hauling with, then ask me again.".into();
    }
    let round = |x: f64| crate::logbook::group((x / 1000.0).round() as i64 * 1000);
    let here = crate::trade::here().map(|h| h.0);
    let mut ask = Ask { from: want.from.or(here), scu, budget: wallet(snap), systems: vec![system_now(snap)], ..Default::default() };
    if let Some(sys) = want.system {
        if !sys.is_empty() {
            if !ask.systems[0].eq_ignore_ascii_case(sys) {
                ask.from = None;
            }
            ask.systems = vec![sys.to_owned()];
        }
        ask.legs = 1;
        let rs = find(dir, &ask, &ship).unwrap_or_default();
        if rs.is_empty() {
            return format!("I can't find a run in {} that pays with {scu} SCU and what's in your wallet.", ask.systems[0]);
        }
        let l: Vec<String> = rs
            .iter()
            .take(3)
            .filter_map(|r| {
                let g = r.legs.last()?;
                let goods = g.loads.iter().map(|l| format!("{} {}", l.scu, l.name)).collect::<Vec<_>>().join(" and ");
                let (a, b) = crate::trade::market(|m| (m.name_of(g.from), m.name_of(g.to)))?;
                Some(format!("{goods} from {a} to {b}, about {} in {:.0} minutes", round(r.profit), r.minutes))
            })
            .collect();
        return format!("The best in {} for {scu} SCU: {}. Say start the trade run for the first.", ask.systems[0], l.join("; "));
    }
    // A place named can be in another system.
    if let Some(sys) = want.from.and_then(|f| crate::trade::market(|m| m.terminal(f).map(|t| text(t, "star_system_name").to_owned())).flatten()).filter(|s| !s.is_empty()) {
        ask.systems = vec![sys];
    }
    let start = ask.from.and_then(|f| crate::trade::market(|m| m.name_of(f))).filter(|n| !n.is_empty());
    // Something to take from there, if anything pays; else where to go for it.
    let mut lead = String::new();
    let mut r = None;
    if ask.from.is_some() {
        r = find(dir, &Ask { loaded: true, ..ask.clone() }, &ship).and_then(|r| r.into_iter().next());
        if r.is_none() {
            lead = format!("Nothing at {} is worth hauling right now, so it starts elsewhere. ", start.clone().unwrap_or_default());
        }
    }
    let Some(r) = r.or_else(|| find(dir, &ask, &ship).and_then(|r| r.into_iter().next())).or_else(|| find(dir, &Ask { from: None, ..ask.clone() }, &ship).and_then(|r| r.into_iter().next())) else {
        return format!("I can't find a trade route in {} that pays with {scu} SCU and what's in your wallet.", ask.systems[0]);
    };
    let st = crate::trade::market(|m| stops(&r, m)).unwrap_or_default();
    let mut l = lead;
    for s in st.iter().take(4) {
        let part = |sell: bool| s.todo.iter().filter(|t| t.sell == sell).map(|t| format!("{:.0} {}", t.scu, t.name)).collect::<Vec<_>>().join(" and ");
        let (sell, buy) = (part(true), part(false));
        l += &match (sell.is_empty(), buy.is_empty()) {
            (true, false) => format!("At {}, buy {buy}. ", s.name),
            (false, true) => format!("At {}, sell {sell}. ", s.name),
            (false, false) => format!("At {}, sell {sell}, then buy {buy}. ", s.name),
            _ => String::new(),
        };
    }
    format!("{l}About {} aUEC in {:.0} minutes. Say start the trade run and I'll take you round.", round(r.profit), r.minutes)
}

// ---- The best runs in the system, for the TRADE page ----

#[derive(Default)]
struct Sys {
    key: String,
    at: Option<std::time::Instant>,
    busy: bool,
    name: String,
    routes: Vec<Route>,
    rows: Vec<String>,
}
static SYS: Mutex<Option<Sys>> = Mutex::new(None);
const SYS_ROWS: usize = 8;

/// A run in one row for the panels; at most 63 bytes.
fn row(r: &Route, m: &Market) -> Option<String> {
    let l = r.legs.last()?;
    let fit = |s: String, n: usize| crate::trade::fit_name(&s, n).replace('|', "/");
    let goods = l.loads.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ");
    let scu: u32 = l.loads.iter().map(|x| x.scu).sum();
    let tail = format!("|{:.0}|{:.0}|{:.0}|{scu}", r.profit, r.minutes, r.hourly());
    let mut n = 18;
    loop {
        let s = format!("{} → {}|{}{tail}", fit(m.name_of(l.from), n), fit(m.name_of(l.to), n), fit(goods.clone(), 14));
        if s.len() <= 63 || n <= 6 {
            return Some(s);
        }
        n -= 1;
    }
}

/// Keeps the list current, worked out aside: when you move, your hold or wallet changes, or every
/// few minutes for the prices.
pub fn publish_system(dir: &Path, snap: &mut Snapshot) {
    let system = system_now(snap);
    let (ship, scu) = hauler(snap);
    let money = wallet(snap);
    let here = crate::trade::here().map(|h| h.0);
    // The wallet to about a tenth: every purchase isn't a new list.
    let key = format!("{system}|{here:?}|{ship}|{scu}|{:?}", money.map(|m| (m.max(1.0).log10() * 20.0) as i64));
    let mut g = SYS.lock().expect("system runs");
    let s = g.get_or_insert_with(Sys::default);
    let old = s.at.is_none_or(|t| t.elapsed().as_secs() > if s.rows.is_empty() { 30 } else { 300 });
    if !s.busy && (s.key != key || old) && s.at.is_none_or(|t| t.elapsed().as_secs() >= 3) {
        s.busy = true;
        s.at = Some(std::time::Instant::now());
        let dir = dir.to_path_buf();
        std::thread::spawn(move || {
            let ask = Ask { from: here, scu, budget: money, legs: 1, systems: vec![system.clone()], ..Default::default() };
            let mut hold = hold_of(&ship);
            if hold.scu < scu {
                hold.grids.clear();
            }
            let d = crate::plan::drive_for(&dir, &ship);
            // (Where you are may be no terminal of this system's: then from anywhere.)
            let routes = crate::trade::market(|m| {
                let r = best(m, &ask, &hold, &|x| d.seconds(x), now_s(), SYS_ROWS);
                if r.is_empty() && ask.from.is_some() { best(m, &Ask { from: None, ..ask.clone() }, &hold, &|x| d.seconds(x), now_s(), SYS_ROWS) } else { r }
            })
            .unwrap_or_default();
            let rows = crate::trade::market(|m| routes.iter().filter_map(|r| row(r, m)).collect::<Vec<_>>()).unwrap_or_default();
            let mut g = SYS.lock().expect("system runs");
            let s = g.get_or_insert_with(Sys::default);
            (s.key, s.name, s.routes, s.rows, s.busy) = (key, system, routes, rows, false);
        });
    }
    snap.put(id::SYSR_NAME, if s.name.is_empty() { Value::Absent } else { Value::Str(s.name.clone()) });
    for i in 0..SYS_ROWS {
        snap.put(id::SYSR0 + i as u16, s.rows.get(i).cloned().map_or(Value::Absent, Value::Str));
    }
}

/// One of those, tapped on a panel: that's the run you're on now.
pub fn start_system(dir: &Path, i: usize) -> bool {
    let r = SYS.lock().expect("system runs").as_ref().and_then(|s| s.routes.get(i).cloned());
    r.is_some_and(|r| start(dir, &r))
}

/// "What's next on the trade run?"
pub fn next_spoken(dir: &Path) -> String {
    match run(dir) {
        None => "You're not on a trade run. Ask me to plan a trade route.".into(),
        Some(r) if r.over => format!("The trade run's done: {} aUEC made.", crate::logbook::group(r.made().round() as i64)),
        Some(r) => {
            let s = &r.stops[r.at];
            let left: Vec<String> = s.todo.iter().filter(|t| !t.over()).map(|t| format!("{} {:.0} {}", if t.sell { "sell" } else { "buy" }, t.scu - t.done, t.name)).collect();
            format!("Stop {} of {}, {}: {}.", r.at + 1, r.stops.len(), s.name, if left.is_empty() { "nothing left to do".into() } else { left.join(", then ") })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn market() -> Market {
        let t = |id: i64, n: &str, sys: &str| json!({"id": id, "displayname": n, "star_system_name": sys, "is_available_live": 1, "id_space_station": 1});
        let p = |term: i64, c: i64, n: &str, buy: f64, sell: f64, stock: f64, demand: f64, sizes: &str| json!({"id_terminal": term, "id_commodity": c, "commodity_name": n, "price_buy": buy, "price_sell": sell, "scu_buy": stock, "scu_sell": demand, "status_buy": 5, "status_sell": 2, "container_sizes": sizes, "date_modified": 1000.0});
        Market {
            terminals: vec![t(1, "Alpha", "Stanton"), t(2, "Beta", "Stanton"), t(3, "Gamma", "Stanton"), t(4, "Pyro One", "Pyro")],
            prices: vec![
                p(1, 10, "Gold", 100.0, 0.0, 500.0, 0.0, "1,2,4,8,16"),
                p(2, 10, "Gold", 0.0, 150.0, 0.0, 30.0, "1,2,4,8,16"),
                p(1, 11, "Tin", 10.0, 0.0, 500.0, 0.0, "1,2,4,8,16"),
                p(2, 11, "Tin", 0.0, 20.0, 0.0, 0.0, "1,2,4,8,16"),
                p(2, 12, "Silk", 50.0, 0.0, 500.0, 0.0, "8,16"),
                p(1, 12, "Silk", 0.0, 90.0, 0.0, 500.0, "8,16"),
                p(3, 13, "Slam", 10.0, 0.0, 500.0, 0.0, "1"),
                p(1, 13, "Slam", 0.0, 9000.0, 0.0, 500.0, "1"),
                p(4, 10, "Gold", 0.0, 900.0, 0.0, 500.0, "1,2,4,8,16"),
            ],
            illegal: [13].into(),
            ships: vec![],
        }
    }

    const HULL_A: Grid = [2, 4, 2, 2, 4, 2];

    #[test]
    fn a_trade_route_is_heard_however_its_asked() {
        // As asked on 27 December ("tell me" was taken for Tellurium).
        let here = Some(Want::default());
        let sys = |s| Some(Want { from: None, system: Some(s) });
        for (t, w) in [
            ("i don't know but tell me what a good trade route would be", here),
            ("what should i haul", here),
            ("what's a good trade route starting from here", here),
            ("what are the most profitable runs in the system", sys("")),
            ("best trade runs in pyro", sys("Pyro")),
            ("start the trade run", None),
            ("what's next on the trade run", None),
            ("how does a trade route work", None),
            ("tell me about area 18", None),
        ] {
            *ASKED.lock().unwrap() = None;
            assert_eq!(asked(t), w, "{t}");
        }
    }

    #[test]
    fn a_run_fits_a_panels_row() {
        let m = market();
        let r = Route { legs: vec![Leg { from: 1, to: 2, minutes: 9.0, loads: vec![Load { name: "Distilled Spirits of the Verse".into(), scu: 4608, ..Default::default() }] }], profit: 123_456_789.0, minutes: 131.0, cost: 1.0 };
        let l = row(&r, &m).unwrap();
        assert!(l.len() <= 63 && l.split('|').count() == 6 && l.ends_with("|4608"), "{l}");
    }

    #[test]
    fn never_flies_empty_and_mixes_loads() {
        let m = market();
        let ask = Ask { from: Some(1), scu: 64, legs: 2, ..Default::default() };
        let r = best(&m, &ask, &Hold::of(vec![HULL_A; 4]), &|_| 60.0, 1000.0, 3);
        let b = &r[0];
        assert_eq!(b.legs.iter().map(|l| (l.from, l.to)).collect::<Vec<_>>(), [(1, 2), (2, 1)]);
        // They only want 30 gold: tin takes the rest of the room.
        let l0: Vec<(&str, u32)> = b.legs[0].loads.iter().map(|l| (l.name.as_str(), l.scu)).collect();
        assert_eq!(l0, [("Gold", 30), ("Tin", 34)]);
        assert_eq!(b.legs[1].loads[0].scu, 64);
        assert!((b.profit - (30.0 * 50.0 + 34.0 * 10.0 + 64.0 * 40.0)).abs() < 0.1, "{b:?}");
        assert!((b.cost - (30.0 * 100.0 + 34.0 * 10.0)).abs() < 0.1);
        // Nothing illegal unless asked for.
        assert!(r.iter().all(|r| r.legs.iter().all(|l| l.loads.iter().all(|x| x.name != "Slam"))));
        let bad = best(&m, &Ask { illegal: true, ..ask.clone() }, &Hold::of(vec![HULL_A; 4]), &|_| 60.0, 1000.0, 3);
        assert!(bad.iter().any(|r| r.legs.iter().any(|l| l.loads.iter().any(|x| x.name == "Slam"))));
        // There and back only.
        for r in best(&m, &Ask { round: true, legs: 4, from: None, ..ask.clone() }, &Hold::of(vec![HULL_A; 4]), &|_| 60.0, 1000.0, 3) {
            assert_eq!(r.legs[0].from, r.legs.last().unwrap().to);
        }
        // Another system only when it's asked for.
        assert!(r.iter().all(|r| r.legs.iter().all(|l| l.to != 4)));
        let far = best(&m, &Ask { systems: vec!["Stanton".into(), "Pyro".into()], hourly: false, legs: 1, ..ask.clone() }, &Hold::of(vec![HULL_A; 4]), &|_| 60.0, 1000.0, 1);
        assert_eq!(far[0].legs[0].to, 4);
        // What you can pay for is all you buy; and old prices aren't planned with.
        let poor = best(&m, &Ask { budget: Some(500.0), legs: 1, ..ask.clone() }, &Hold::of(vec![HULL_A; 4]), &|_| 60.0, 1000.0, 1);
        assert!(poor[0].cost <= 500.0);
        assert!(best(&m, &ask, &Hold { scu: 64, largest: 32, grids: vec![] }, &|_| 60.0, 1000.0 + STALE_S * 2.0, 1).is_empty());
    }

    #[test]
    fn a_hold_the_files_only_have_part_of() {
        let tail = vec![[2, 3, 1, 1, 2, 1]];
        // Constellation Taurus: only its tail grid is in the loadout.
        assert_eq!(Hold::checked(tail.clone(), Some((174, "1,2,4,8,16,24,32"))), Hold { scu: 174, largest: 32, grids: vec![] });
        assert_eq!(Hold::checked(vec![HULL_A; 4], Some((64, "1,2,4,8,16"))).grids.len(), 4);
        assert_eq!(Hold::checked(tail, None).scu, 6);
        let s = |a: &str, b: &str, n| (a.to_owned(), b.to_owned(), n, String::new());
        let list = [s("Constellation Taurus", "RSI Constellation Taurus", 174), s("Hull A", "MISC Hull A", 64), s("Freelancer", "MISC Freelancer", 66), s("Freelancer MAX", "MISC Freelancer MAX", 120)];
        assert_eq!(in_uex(&list, "MISC Freelancer MAX").unwrap().2, 120);
        assert_eq!(in_uex(&list, "MISC Freelancer").unwrap().2, 66);
        assert!(in_uex(&list, "Aegis Gladius").is_none());
    }

    #[test]
    fn a_small_hold_takes_no_big_boxes() {
        let m = market();
        // One 1 by 1 by 4 grid that takes 1 SCU boxes only: no silk (8s and 16s).
        let r = best(&m, &Ask { from: Some(2), scu: 4, legs: 1, ..Default::default() }, &Hold::of(vec![[1, 4, 1, 1, 1, 1]]), &|_| 60.0, 1000.0, 5);
        assert!(r.iter().all(|r| r.legs.iter().flat_map(|l| &l.loads).all(|l| l.name != "Silk" && l.boxes.iter().all(|b| b.0 == 1))), "{r:?}");
    }

    #[test]
    fn ticks_off_what_you_did() {
        let dir = std::env::temp_dir().join(format!("ss-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let m = market();
        let r = best(&m, &Ask { from: Some(1), scu: 64, legs: 2, ..Default::default() }, &Hold::of(vec![HULL_A; 4]), &|_| 60.0, 1000.0, 1).remove(0);
        let s = stops(&r, &m);
        assert_eq!(what(&s[0]), "Buy 30 Gold (1×16, 1×8, 1×4, 1×2); Buy 34 Tin (2×16, 1×2)");
        assert_eq!(s.len(), 3);
        with(&dir, |x| *x = Some(Run { stops: s, planned: r.profit, ..Default::default() }));
        let d = |term, sell, name: &str, scu, total| crate::tradelog::Deal { term, sell, name: name.into(), scu, total, ..Default::default() };
        dealt(&dir, &d(1, false, "Gold", 30.0, 3000.0));
        assert_eq!(run(&dir).unwrap().at, 0);
        assert!(next_spoken(&dir).contains("buy 34 Tin"));
        // Only 20 tin to be had: that's what gets sold there.
        dealt(&dir, &d(1, false, "Tin", 20.0, 200.0));
        enough(&dir);
        let x = run(&dir).unwrap();
        assert_eq!((x.at, x.stops[1].todo.iter().find(|t| t.sell && t.name == "Tin").unwrap().scu), (1, 20.0));
        dealt(&dir, &d(2, true, "Gold", 0.0, 4500.0));
        dealt(&dir, &d(2, true, "Tin", 20.0, 400.0));
        // Turned down: back on the list.
        undealt(&dir, &d(2, true, "Tin", 20.0, 400.0));
        assert!(next_spoken(&dir).contains("sell 20 Tin"), "{}", next_spoken(&dir));
        dealt(&dir, &d(2, true, "Tin", 20.0, 400.0));
        dealt(&dir, &d(2, false, "Silk", 64.0, 3200.0));
        assert_eq!(run(&dir).unwrap().at, 2);
        dealt(&dir, &d(1, true, "Silk", 64.0, 5760.0));
        let x = run(&dir).unwrap();
        assert!(x.over);
        assert_eq!(x.made(), 4500.0 + 400.0 - 3200.0 + 5760.0 - 3200.0);
        let mut snap = Snapshot::empty();
        publish(&dir, &mut snap);
        assert!(matches!(snap.get(id::RUN_STOP), Value::Str(s) if s == "3|3|4260|1|Alpha"), "{:?}", snap.get(id::RUN_STOP));
        SAY.lock().unwrap().clear();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Development: routes from UEX's real market. UEX=folder with commodities_prices_all.json and terminals.json.
    #[test]
    #[ignore]
    fn real_market() {
        let d = std::env::var("UEX").unwrap();
        let g = |f: &str| serde_json::from_slice::<J>(&std::fs::read(format!("{d}/{f}.json")).unwrap()).unwrap()["data"].as_array().unwrap().clone();
        if let (Ok(c), Ok(p)) = (std::fs::read(format!("{d}/oc.json")), std::fs::read(format!("{d}/pois.json"))) {
            let mut s = crate::starmap::DATA.lock().unwrap();
            s.containers = crate::starmap::parse_containers(&serde_json::from_slice(&c).unwrap());
            s.pois = crate::starmap::parse_pois(&serde_json::from_slice(&p).unwrap());
            s.index();
        }
        let illegal = g("commodities").iter().filter(|c| num(c, "is_illegal") > 0.0).map(|c| num(c, "id") as i64).collect();
        let m = Market { terminals: g("terminals"), prices: g("commodities_prices_all"), illegal, ships: vec![] };
        println!("{} of {} terminals placed", m.terminals.iter().filter(|t| place_of(t).is_some()).count(), m.terminals.len());
        println!("{:#}", crate::belts::report());
        for (what, ask, grids) in [
            ("Hull A, Stanton, 3 legs an hour", Ask { scu: 64, ..Default::default() }, vec![HULL_A; 4]),
            ("Hull A, round, 4", Ask { scu: 64, legs: 4, round: true, ..Default::default() }, vec![HULL_A; 4]),
            ("696 SCU, all systems, 6, profit, 2M", Ask { scu: 696, legs: 6, hourly: false, budget: Some(2e6), systems: vec!["Stanton".into(), "Pyro".into(), "Nyx".into()], ..Default::default() }, vec![[6, 9, 4, 6, 8, 2], [8, 15, 4, 6, 8, 2]]),
        ] {
            let t = std::time::Instant::now();
            let r = best(&m, &ask, &Hold::of(grids), &|x| 30.0 + x / 1.5e8, now_s(), 2);
            println!("== {what}: {:.2} s", t.elapsed().as_secs_f32());
            for r in r {
                println!("  {:.0} in {:.0} min ({:.0}/h), cost {:.0}", r.profit, r.minutes, r.hourly(), r.cost);
                for s in stops(&r, &m) {
                    println!("    {}: {}", s.name, what_(&s));
                }
            }
        }
    }
    fn what_(s: &Stop) -> String { what(s) }
}
