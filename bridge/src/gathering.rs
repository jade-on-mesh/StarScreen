//! The gathering list: what the blueprints and Wikelo trades you put on it still take, added up and
//! sorted by where to get it, so one flight covers as much as it can. The Wikelo trade you track is
//! on it by itself. A list for the panels (makes.rs and sheets.rs have the format), a card in the app
//! and a few words on the RES page.
//!
//! Where: the game's harvest data (planets and moons), the places StarMap's explorers saw something
//! at, your own finds, and UEX's terminals for what's sold by the SCU. What none of them has turns
//! up as loot, in a shop or as a reward.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};

use crate::fields_gen::id;
use crate::gamedata::GameData;
use crate::gather::{base, Seen};
use crate::makes::{amount, back, Now, NO_DATA};
use crate::navigator::Target;
use crate::plan::Stop;
use crate::sheets::plain;
use crate::snapshot::Snapshot;
use crate::wire::{truncate_utf8, Value};

/// Something to make or trade for, and how many times over.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// "make:LifeGuard Refill", or a Wikelo trade's key: as in wikelo.rs.
    pub key: String,
    #[serde(default = "one")]
    pub n: u32,
}
fn one() -> u32 {
    1
}
const MOST: usize = 40;

static BOOK: Mutex<Option<(PathBuf, Vec<Entry>)>> = Mutex::new(None);

fn with<R>(dir: &Path, f: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
    let file = dir.join("gathering.json");
    let mut g = BOOK.lock().expect("gathering");
    if g.as_ref().is_none_or(|b| b.0 != dir) {
        *g = Some((dir.to_path_buf(), std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()));
    }
    let list = &mut g.as_mut().expect("gathering").1;
    let before = list.clone();
    let r = f(list);
    list.truncate(MOST);
    if *list != before {
        if let Ok(b) = serde_json::to_vec_pretty(list) {
            let _ = std::fs::write(file, b);
        }
        *STALE.lock().expect("gathering stale") = true;
    }
    r
}
static STALE: Mutex<bool> = Mutex::new(true);

pub fn listed(dir: &Path, key: &str) -> bool {
    with(dir, |l| l.iter().any(|e| e.key == key))
}
/// How many times over; 0 takes it off.
pub fn set(dir: &Path, key: &str, n: u32) {
    with(dir, |l| match l.iter().position(|e| e.key == key) {
        Some(i) if n == 0 => {
            l.remove(i);
        }
        Some(i) => l[i].n = n.min(99),
        None if n > 0 => l.push(Entry { key: key.to_owned(), n: n.min(99) }),
        None => {}
    });
}

/// What it's called.
fn name_of(gd: &GameData, key: &str) -> Option<String> {
    match key.strip_prefix("make:") {
        Some(n) => gd.recipes.iter().find(|r| r.name == n).map(|r| r.name.clone()),
        None => gd.wikelo.iter().find(|t| t.key == key).map(|t| t.title.clone()),
    }
}

/// What's on it, and the trade you track after that (true) unless it's on the list already.
fn entries(dir: &Path, gd: &GameData, contract: &str) -> Vec<(Entry, bool)> {
    let mut v: Vec<(Entry, bool)> = with(dir, |l| l.clone()).into_iter().filter(|e| name_of(gd, &e.key).is_some()).map(|e| (e, false)).collect();
    if let Some(t) = gd.wikelo.iter().find(|t| !contract.is_empty() && t.title.eq_ignore_ascii_case(contract.trim())) {
        if !v.iter().any(|e| e.0.key == t.key) {
            v.push((Entry { key: t.key.clone(), n: 1 }, true));
        }
    }
    v
}

/// One thing, over everything that takes it.
#[derive(Clone, Debug, PartialEq)]
struct Total {
    item: String,
    n: f32,
    scu: bool,
    quality: u32,
    /// Still to get, and what's been seen of it.
    left: f32,
    seen: f32,
}

/// Everything the entries take, by name. What you said you have counts for the entry you said it
/// of; what's been seen counts once, for whatever else takes it.
fn totals(gd: &GameData, list: &[(Entry, bool)], seen: &Seen, said: &dyn Fn(&str, &str) -> Option<u32>) -> Vec<Total> {
    let mut v: BTreeMap<String, Total> = BTreeMap::new();
    let mut open: BTreeMap<String, f32> = BTreeMap::new();
    for (e, _) in list {
        for w in crate::makes::needs_of(gd, &e.key) {
            let need = w.n * e.n as f32;
            let t = v.entry(w.item.to_lowercase()).or_insert_with(|| Total { item: w.item.clone(), n: 0.0, scu: w.scu, quality: 0, left: 0.0, seen: if w.scu { seen.scu(&w.item) } else { seen.pieces(&w.item) as f32 } });
            t.n += need;
            t.quality = t.quality.max(w.quality);
            match said(&e.key, &w.item) {
                Some(x) if w.scu => t.left += if x as f32 >= need.ceil() { 0.0 } else { need },
                Some(x) => t.left += (need - x as f32).max(0.0),
                None => *open.entry(w.item.to_lowercase()).or_default() += need,
            }
        }
    }
    for (k, n) in open {
        if let Some(t) = v.get_mut(&k) {
            t.left += (n - t.seen).max(0.0);
            if t.left < 1e-4 {
                t.left = 0.0;
            }
        }
    }
    v.into_values().collect()
}

/// A tick on a thing: you have all of it, or not after all.
fn tick(gd: &GameData, list: &[(Entry, bool)], t: &Total) {
    let on = t.left <= 0.0;
    for (e, _) in list {
        for w in crate::makes::needs_of(gd, &e.key).iter().filter(|w| w.item.eq_ignore_ascii_case(&t.item)) {
            crate::wikelo::set(&e.key, &w.item, if on { 0 } else { (w.n * e.n as f32).ceil().max(1.0) as u32 });
        }
    }
    *STALE.lock().expect("gathering stale") = true;
}

/// Somewhere to get a thing.
#[derive(Clone, Debug, PartialEq)]
struct Source {
    /// Navigation's key.
    key: String,
    name: String,
    /// The planet or moon a place is on.
    on: String,
    system: String,
    /// "by ship, 12%".
    how: String,
    /// How good a place it is for it, 0 to 1 (your own find 2).
    worth: f64,
    dist: Option<f64>,
}

/// Every place known for a thing.
fn sources(gd: &GameData, t: &Total) -> Vec<Source> {
    let b = base(&t.item);
    if b.len() < 3 {
        return Vec::new();
    }
    let mut out = Vec::new();
    {
        let sm = crate::starmap::DATA.lock().expect("starmap");
        // Planets and moons, by how much of what's there it is.
        let mut hits = Vec::new();
        for (code, list) in &gd.harvest {
            for h in list {
                let n = h.name.to_lowercase();
                if n != b && !(b.len() > 4 && (n.contains(&b) || b.contains(&n) && n.len() > 4)) {
                    continue;
                }
                if let Some(c) = sm.containers.iter().find(|c| &c.code == code) {
                    let how = match h.kind { 'S' => "by ship", 'G' => "by ROC", 'F' => "by hand", 'W' => "salvage", _ => "pick" };
                    hits.push((c.id, c.body.name.clone(), c.body.system.clone(), how, f64::from(h.share)));
                }
            }
        }
        let best = hits.iter().map(|h| h.4).fold(0.01, f64::max);
        for (n, name, system, how, share) in hits {
            let pc = if share < 1.0 { "<1%".to_owned() } else { format!("{share:.0}%") };
            out.push(Source { key: Target::Body(n).key(), name, on: String::new(), system, how: format!("{how}, {pc}"), worth: (share / best).clamp(0.05, 1.0), dist: None });
        }
        // Places where someone saw it: ores and plants by name, a beast by its kind ("Kopion - Tundra").
        let has = |list: &str, whole: bool| {
            list.to_lowercase().split(',').any(|x| {
                let x = x.trim();
                let w: Vec<&str> = x.split([' ', '-']).filter(|w| w.len() > 2).collect();
                if whole { x == b || (b.len() > 4 && x.starts_with(&b)) } else { w.len() > 1 && w.iter().all(|w| b.split(' ').any(|y| y == *w)) }
            })
        };
        for p in sm.pois.iter().filter(|p| !(p.minerals.is_empty() && p.harvestables.is_empty() && p.animals.is_empty())) {
            if p.name.starts_with("Test ") || crate::navigator::raw_name(&p.name) {
                continue;
            }
            let how = if has(&p.minerals, true) { "seen there" } else if has(&p.harvestables, true) { "pick" } else if has(&p.animals, false) { "hunt" } else { continue };
            out.push(Source { key: Target::Poi(p.id).key(), name: p.name.clone(), on: p.planet.clone(), system: p.system.clone(), how: how.into(), worth: 0.7, dist: None });
        }
    }
    for (n, name, at) in crate::finds::rows() {
        if name.to_lowercase().starts_with(&b) {
            let system = String::new();
            out.push(Source { key: Target::Poi(-(crate::finds::BASE + n)).key(), name: format!("Your find, {at}"), on: String::new(), system, how: "you logged it".into(), worth: 2.0, dist: None });
        }
    }
    // Sold by the SCU: at its cheapest, or a little dearer nearby. (Not when it has to be good: UEX
    // doesn't say how good the shops' is.)
    if t.quality == 0 {
        let sold = crate::trade::market(|m| {
            m.prices
                .iter()
                .filter(|p| crate::trade::num(p, "price_buy") > 0.0 && base(p["commodity_name"].as_str().unwrap_or("")) == b)
                .filter_map(|p| {
                    let at = m.terminals.iter().find(|x| x["id"] == p["id_terminal"])?;
                    let (key, _) = crate::tradeplan::place_of(at)?;
                    let name = ["space_station_name", "city_name", "outpost_name", "displayname"].iter().filter_map(|k| at[*k].as_str()).find(|n| !n.is_empty())?;
                    Some((key, name.to_owned(), at["star_system_name"].as_str().unwrap_or("").to_owned(), crate::trade::num(p, "price_buy")))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
        let low = sold.iter().map(|s| s.3).fold(f64::MAX, f64::min);
        let only = if out.is_empty() { 1.0 } else { 0.5 };
        out.extend(sold.into_iter().map(|(key, name, system, price)| Source { key, name, on: String::new(), system, how: format!("buy, {} a SCU", crate::sheets::thousands(price as u64)), worth: only * (low / price).clamp(0.2, 1.0), dist: None }));
    }
    let me = crate::navigator::me();
    for s in &mut out {
        s.dist = me.as_ref().and_then(|m| crate::navigator::spot(&s.key).and_then(|p| crate::plan::apart(&p, m)));
        if s.system.is_empty() {
            s.system = crate::navigator::place_pos(&s.key).map(|p| p.1).unwrap_or_default();
        }
    }
    // (Each place once: at its best.)
    out.sort_by(|a, b| b.worth.total_cmp(&a.worth));
    let mut seen = BTreeSet::new();
    out.retain(|s| seen.insert(s.key.clone()));
    out
}

/// A place and the things to get there (numbers in the list of totals).
#[derive(Clone, Debug, PartialEq)]
struct Group {
    key: String,
    name: String,
    on: String,
    system: String,
    dist: Option<f64>,
    items: Vec<(usize, String)>,
}

impl Group {
    /// "Lamina Borehole, Daymar".
    fn full(&self) -> String {
        if self.on.is_empty() { self.name.clone() } else { format!("{}, {}", self.name, self.on) }
    }
}

/// The fewest places that cover everything, the good and near ones first: again and again the one
/// that is worth most for what's still open. `at` is your system.
fn group(want: &[(usize, Vec<Source>)], at: &str) -> Vec<Group> {
    let mut open: Vec<&(usize, Vec<Source>)> = want.iter().filter(|w| !w.1.is_empty()).collect();
    let mut out = Vec::new();
    while !open.is_empty() {
        let mut score: BTreeMap<&str, (f64, &Source)> = BTreeMap::new();
        for s in open.iter().flat_map(|w| &w.1) {
            // Another system is a trip of its own; far off counts a little less.
            let near = if !at.is_empty() && !s.system.eq_ignore_ascii_case(at) { 0.35 } else { 1.0 / (1.0 + s.dist.unwrap_or(0.0) / 6e10) };
            score.entry(&s.key).or_insert((0.0, s)).0 += s.worth * near;
        }
        let Some((_, best)) = score.into_values().max_by(|a, b| a.0.total_cmp(&b.0).then_with(|| b.1.key.cmp(&a.1.key))) else { break };
        let best = best.clone();
        let mut items = Vec::new();
        open.retain(|w| {
            // What there's hardly any of there is left for a better place.
            let top = w.1.iter().map(|s| s.worth).fold(0.0, f64::max);
            let here = w.1.iter().find(|s| s.key == best.key).filter(|s| s.worth >= top * 0.3);
            if let Some(s) = here {
                items.push((w.0, s.how.clone()));
            }
            here.is_none()
        });
        if items.is_empty() {
            // (Won by many poor ones: each to its own best place.)
            let w = open.remove(0);
            if let Some(s) = w.1.first() {
                out.push(Group { key: s.key.clone(), name: s.name.clone(), on: s.on.clone(), system: s.system.clone(), dist: s.dist, items: vec![(w.0, s.how.clone())] });
            }
            continue;
        }
        out.push(Group { key: best.key, name: best.name, on: best.on, system: best.system, dist: best.dist, items });
    }
    // (The same place twice, from the exception above.)
    let mut merged: Vec<Group> = Vec::new();
    for g in out {
        match merged.iter_mut().find(|m| m.key == g.key && m.name == g.name) {
            Some(m) => m.items.extend(g.items),
            None => merged.push(g),
        }
    }
    let away = |g: &Group| !at.is_empty() && !g.system.eq_ignore_ascii_case(at);
    merged.sort_by(|a, b| away(a).cmp(&away(b)).then(a.dist.unwrap_or(f64::MAX).total_cmp(&b.dist.unwrap_or(f64::MAX))).then(b.items.len().cmp(&a.items.len())).then(a.name.cmp(&b.name)));
    merged
}

/// The whole list worked out.
struct List {
    entries: Vec<(Entry, bool)>,
    names: Vec<String>,
    totals: Vec<Total>,
    /// Sources of what's still to get, by its number in `totals`.
    from: Vec<(usize, Vec<Source>)>,
    groups: Vec<Group>,
    /// The kinds of place that have the rest as loot: label, nearest one, things and how rare.
    loot: Vec<(String, String, Vec<(usize, String)>)>,
    /// What nothing is known of.
    rest: Vec<usize>,
}

fn work(dir: &Path, gd: &GameData, contract: &str) -> List {
    let entries = entries(dir, gd, contract);
    let names = entries.iter().map(|e| name_of(gd, &e.0.key).unwrap_or_default()).collect();
    let totals = totals(gd, &entries, &crate::gather::seen(), &crate::wikelo::said);
    let from: Vec<(usize, Vec<Source>)> = totals.iter().enumerate().filter(|t| t.1.left > 0.0).map(|(i, t)| (i, sources(gd, t))).collect();
    let at = crate::navigator::VIEW.lock().expect("nav view").system.clone();
    let groups = group(&from, &at);
    let mut kinds: BTreeMap<String, (Vec<String>, Vec<(usize, String)>)> = BTreeMap::new();
    let mut rest = Vec::new();
    // The same way: each thing under the kind of place that has most of them.
    let mut by: Vec<(usize, Vec<(String, String, Vec<String>)>)> = from.iter().filter(|f| f.1.is_empty()).map(|f| (f.0, crate::loot::kinds_with(&gd.loot, &gd.names, &totals[f.0].item))).collect();
    by.retain(|b| if b.1.is_empty() { rest.push(b.0); false } else { true });
    while !by.is_empty() {
        let mut n: BTreeMap<&str, usize> = BTreeMap::new();
        for k in by.iter().flat_map(|b| &b.1) {
            *n.entry(&k.0).or_default() += 1;
        }
        let Some(best) = n.into_iter().max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0))).map(|x| x.0.to_owned()) else { break };
        by.retain(|b| match b.1.iter().find(|k| k.0 == best) {
            Some(k) => {
                let e = kinds.entry(best.clone()).or_insert_with(|| (k.2.clone(), Vec::new()));
                e.1.push((b.0, k.1.clone()));
                false
            }
            None => true,
        });
    }
    let loot = kinds.into_iter().map(|(l, (places, items))| {
        let near = crate::navigator::nearest_of(&places, 1).into_iter().next().map(|p| match p.2 { Some(d) => format!("{}, {d}", p.0), None => String::new() }).unwrap_or_default();
        (l, near, items)
    }).collect();
    List { entries, names, totals, from, groups, loot, rest }
}

impl List {
    fn done(&self) -> usize {
        self.totals.iter().filter(|t| t.left <= 0.0).count()
    }
    /// How many of an entry's things are in: (got, of).
    fn part(&self, gd: &GameData, e: &Entry) -> (usize, usize) {
        let mut names: Vec<String> = crate::makes::needs_of(gd, &e.key).into_iter().map(|w| w.item.to_lowercase()).collect();
        names.sort();
        names.dedup();
        (names.iter().filter(|n| self.totals.iter().any(|t| t.item.to_lowercase() == **n && t.left <= 0.0)).count(), names.len())
    }
    /// Every place anything is to be had at, by key: their numbers in the panels' rows.
    fn places(&self) -> Vec<(&str, &Source)> {
        let m: BTreeMap<&str, &Source> = self.from.iter().flat_map(|f| &f.1).map(|s| (s.key.as_str(), s)).collect();
        m.into_iter().collect()
    }
    fn thing(&self, i: usize) -> String {
        let t = &self.totals[i];
        format!("{} {}", amount(if t.left > 0.0 { t.left } else { t.n }, t.scu), t.item)
    }
    /// "5 Jaclium (Ore), 2 Iron".
    fn things(&self, items: &[(usize, String)]) -> String {
        items.iter().map(|i| self.thing(i.0)).collect::<Vec<_>>().join(", ")
    }
    /// A stop for tonight's plan.
    fn stop(&self, g: &Group) -> Stop {
        let buy = g.items.iter().all(|i| i.1.starts_with("buy"));
        Stop { key: g.key.clone(), name: g.name.clone(), what: format!("{} {}", if buy { "Buy" } else { "Gather" }, self.things(&g.items)), stay_min: if buy { 10.0 } else { 20.0 }, ..Default::default() }
    }
}

// ---- The panels' list ---------------------------------------------------------------------------
// Rows by number: an entry; then what's below, each plus the number of the thing or the place.

const ITEM: i16 = 1_000;
const PLACE: i16 = 3_000;
const GO: i16 = 8_000;
const PLAN: i16 = 13_000;
const SHOP: i16 = 18_000;
const HAVE: i16 = 22_000;
const MORE: i16 = 24_000;
const LESS: i16 = 24_100;
const OFF: i16 = 24_200;
const KEEP: i16 = 24_300;
const ALL: i16 = 24_400;
const SHOPS: i16 = 6;

fn at(arg: i16, from: i16, to: i16) -> Option<usize> {
    (arg >= from && arg < to).then(|| (arg - from) as usize)
}

pub fn lines(dir: &Path, op: u8, arg: i16, now: &Now) -> String {
    let Some(gd) = crate::gamedata::current() else { return format!("T\tGathering\n{NO_DATA}") };
    let l = work(dir, &gd, &now.contract);
    let press = op == 1;
    if let Some(i) = at(arg, ITEM, PLACE).filter(|i| *i < l.totals.len()) {
        if !press {
            return item_lines(dir, &l, i, "");
        }
        tick(&gd, &l.entries, &l.totals[i]);
        return top_lines(&work(dir, &gd, &now.contract), &gd, "");
    }
    if let Some(i) = at(arg, HAVE, MORE).filter(|i| *i < l.totals.len()) {
        if press {
            tick(&gd, &l.entries, &l.totals[i]);
        }
        return item_lines(dir, &work(dir, &gd, &now.contract), i, "");
    }
    let place = |from, to| at(arg, from, to).and_then(|p| l.places().get(p).map(|x| (p, x.0.to_owned())));
    if let Some((p, _)) = place(PLACE, GO) {
        return place_lines(&l, p, "");
    }
    if let Some((p, key)) = place(GO, PLAN) {
        let name = l.places()[p].1.name.clone();
        if press {
            crate::tonight::lead(Some(key));
        }
        return place_lines(&l, p, &format!("Course set for {name}."));
    }
    if let Some((p, _)) = place(PLAN, SHOP) {
        let said = if press { crate::tonight::add_stops(dir, vec![l.stop(&there(&l, p))]) } else { String::new() };
        return place_lines(&l, p, &said);
    }
    if let Some(k) = at(arg, SHOP, HAVE) {
        let (i, s) = (k / SHOPS as usize, k % SHOPS as usize);
        if i >= l.totals.len() {
            return top_lines(&l, &gd, "");
        }
        let mut said = String::new();
        if let (true, Some(Ok(shops))) = (press, shops(dir, &l.totals[i].item)) {
            if let Some((place, _)) = shops.get(s) {
                let town = place.rsplit(" at ").next().unwrap_or(place).split(',').next().unwrap_or(place).trim();
                let (key, name) = crate::navigator::place_said(town).unwrap_or_else(|| (String::new(), town.to_owned()));
                said = crate::tonight::add_stops(dir, vec![Stop { key, name, what: format!("Buy {}", l.thing(i)), stay_min: 10.0, ..Default::default() }]);
            }
        }
        return item_lines(dir, &l, i, &said);
    }
    for (from, to) in [(MORE, LESS), (LESS, OFF), (OFF, KEEP), (KEEP, ALL)] {
        let Some((e, _)) = at(arg, from, to).and_then(|e| l.entries.get(e)) else { continue };
        if press {
            set(dir, &e.key, if from == MORE { e.n + 1 } else if from == LESS { (e.n - 1).max(1) } else if from == KEEP { e.n } else { 0 });
        }
        let new = work(dir, &gd, &now.contract);
        return match new.entries.iter().position(|x| x.0.key == e.key) {
            Some(i) if from != OFF => entry_lines(&new, &gd, i),
            _ => top_lines(&new, &gd, ""),
        };
    }
    if arg == ALL {
        let said = if press { crate::tonight::add_stops(dir, l.groups.iter().map(|g| l.stop(g)).collect()) } else { String::new() };
        return top_lines(&l, &gd, &said);
    }
    match usize::try_from(arg).ok().filter(|e| *e < l.entries.len()) {
        Some(e) => entry_lines(&l, &gd, e),
        None => top_lines(&l, &gd, ""),
    }
}

fn note(said: &str) -> String {
    if said.is_empty() { String::new() } else { format!("N\t{}\n", plain(said)) }
}

fn far(d: Option<f64>, system: &str) -> String {
    d.map_or_else(|| plain(system), crate::navcore::fmt_dist)
}

fn top_lines(l: &List, gd: &GameData, said: &str) -> String {
    let mut o = "T\tGathering\n".to_owned() + &note(said);
    if l.entries.is_empty() {
        return o + "N\tNothing on the list. Open a blueprint under Crafting or one of Wikelo's trades, and touch \"On the gathering list\". A Wikelo trade you track comes here by itself.\n";
    }
    let _ = writeln!(o, "H\t{} of {} in\t{}", l.done(), l.totals.len(), if l.groups.len() > 1 { format!("{} places", l.groups.len()) } else { String::new() });
    if l.groups.len() > 1 {
        let _ = writeln!(o, "I\t{ALL}\t4\tAdd all {} places to tonight's plan\t", l.groups.len());
    }
    let places = l.places();
    for g in &l.groups {
        let _ = writeln!(o, "H\t{}{}\t{}", plain(&g.full()), if g.dist.is_some() { String::new() } else { format!(", {}", plain(&g.system)) }, g.dist.map(crate::navcore::fmt_dist).unwrap_or_default());
        for (i, how) in &g.items {
            let _ = writeln!(o, "I\t{}\t2\t{}{}\t{}", ITEM + *i as i16, plain(&l.thing(*i)), quality(&l.totals[*i]), plain(how));
        }
        if let Some(p) = places.iter().position(|p| p.0 == g.key) {
            let _ = writeln!(o, "I\t{}\t3\tGo there, or find it elsewhere\t", PLACE + p as i16);
        }
    }
    for (label, near, items) in &l.loot {
        let _ = writeln!(o, "H\tLoot: {}\t{}", plain(label), plain(near));
        for (i, rare) in items {
            let _ = writeln!(o, "I\t{}\t2\t{}\t{}", ITEM + *i as i16, plain(&l.thing(*i)), plain(rare));
        }
    }
    if !l.rest.is_empty() {
        o += "H\tFrom a shop, or a reward\t\n";
        for i in &l.rest {
            let _ = writeln!(o, "I\t{}\t3\t{}\t", ITEM + *i as i16, plain(&l.thing(*i)));
        }
    }
    let got: Vec<usize> = (0..l.totals.len()).filter(|&i| l.totals[i].left <= 0.0).collect();
    if !got.is_empty() {
        let _ = writeln!(o, "H\tYou have\t{}", got.len());
        for i in got {
            let _ = writeln!(o, "I\t{}\t1\t{}\t", ITEM + i as i16, plain(&l.thing(i)));
        }
    }
    // (What it's all for comes last: where to go is what you open this for.)
    let _ = writeln!(o, "H\tOn the list\t{}", l.entries.len());
    for (i, (e, tracked)) in l.entries.iter().enumerate() {
        let (got, of) = l.part(gd, e);
        let _ = writeln!(o, "I\t{i}\t3\t{}{}\t{}", if e.n > 1 { format!("{} x ", e.n) } else { String::new() }, plain(&l.names[i]), if got == of { "ready".to_owned() } else if *tracked { format!("tracked, {got} of {of}") } else { format!("{got} of {of}") });
    }
    o + "N\tWhat you store, buy and carry ticks itself off; touch the rest as you get it. Places: the game's harvest data, StarMap and UEX.\n"
}

fn quality(t: &Total) -> String {
    if t.quality > 0 { format!(", quality {}+", t.quality) } else { String::new() }
}

fn entry_lines(l: &List, gd: &GameData, e: usize) -> String {
    let (x, tracked) = &l.entries[e];
    let mut o = format!("T\t{}\n{}", plain(&l.names[e]), back("The gathering list"));
    let k = e as i16;
    if *tracked {
        let _ = writeln!(o, "N\tHere because you track it.\nI\t{}\t4\tKeep it on the list\t", KEEP + k);
    } else {
        let _ = writeln!(o, "H\t{}\t{}\nI\t{}\t4\tOne more\t", if x.key.starts_with("make:") { "To make" } else { "Times over" }, x.n, MORE + k);
        if x.n > 1 {
            let _ = writeln!(o, "I\t{}\t4\tOne less\t", LESS + k);
        }
        let _ = writeln!(o, "I\t{}\t4\tTake it off the list\t", OFF + k);
    }
    o += "H\tIt takes\t\n";
    for w in crate::makes::needs_of(gd, &x.key) {
        let ok = l.totals.iter().any(|t| t.item.eq_ignore_ascii_case(&w.item) && t.left <= 0.0);
        let _ = writeln!(o, "I\t-1\t0\t{} {}\t{}", amount(w.n * x.n as f32, w.scu), plain(&w.item), if ok { "you have it" } else { "" });
    }
    o
}

/// What there is to get at a place in all, not only what it was chosen for.
fn there(l: &List, p: usize) -> Group {
    let places = l.places();
    let s = places[p].1;
    let items = l.from.iter().filter_map(|f| f.1.iter().find(|x| x.key == s.key).map(|x| (f.0, x.how.clone()))).collect();
    Group { key: s.key.clone(), name: s.name.clone(), on: s.on.clone(), system: s.system.clone(), dist: s.dist, items }
}

fn place_lines(l: &List, p: usize, said: &str) -> String {
    let g = there(l, p);
    let places = l.places();
    let mut o = format!("T\t{}\n{}{}", plain(&g.full()), back("The gathering list"), note(said));
    let _ = writeln!(o, "H\t{}\t{}\nI\t{}\t4\tSet a course\t\nI\t{}\t4\tAdd to tonight's plan\t", plain(&g.system), g.dist.map(crate::navcore::fmt_dist).unwrap_or_default(), GO + p as i16, PLAN + p as i16);
    for (i, how) in &g.items {
        let _ = writeln!(o, "H\t{}\t{}", plain(&l.thing(*i)), plain(how));
        let mut other: Vec<&Source> = l.from.iter().find(|f| f.0 == *i).map(|f| f.1.iter().filter(|s| s.key != g.key).collect()).unwrap_or_default();
        other.sort_by(|a, b| a.dist.unwrap_or(f64::MAX).total_cmp(&b.dist.unwrap_or(f64::MAX)).then(b.worth.total_cmp(&a.worth)));
        for s in other.iter().take(4) {
            if let Some(n) = places.iter().position(|x| x.0 == s.key) {
                let _ = writeln!(o, "I\t{}\t3\t{}, {}\t{}", PLACE + n as i16, plain(&s.name), plain(&s.how), far(s.dist, &s.system));
            }
        }
        if other.is_empty() {
            o += "N\tNo other place known.\n";
        }
    }
    o
}

fn item_lines(dir: &Path, l: &List, i: usize, said: &str) -> String {
    let t = &l.totals[i];
    let ok = t.left <= 0.0;
    let mut o = format!("T\t{}\n{}{}", plain(&t.item), back("The gathering list"), note(said));
    let _ = writeln!(o, "I\t{}\t{}\tI have all {}\t{}", HAVE + i as i16, if ok { 1 } else { 2 }, amount(t.n, t.scu), if t.seen > 0.0 { format!("seen {}", amount(t.seen, t.scu)) } else { String::new() });
    match shops(dir, &t.item) {
        None => o += "W\tLooking in the shops...\n",
        Some(Err(_)) => o += "N\tNo shop is known to sell it: it's loot, or a reward for something.\n",
        Some(Ok(v)) => {
            o += "H\tSold at\taUEC\n";
            for (s, (place, price)) in v.iter().take(SHOPS as usize).enumerate() {
                let _ = writeln!(o, "I\t{}\t4\t{}\t{}", SHOP + i as i16 * SHOPS + s as i16, plain(place), crate::sheets::thousands(*price));
            }
            o += "N\tTouch a shop to add it to tonight's plan. From Cornerstone's Universal Item Finder.\n";
        }
    }
    o
}

/// Shops that sell a thing, cheapest first, looked up when it's opened (only its name is sent).
fn shops(dir: &Path, item: &str) -> Option<Result<Vec<(String, u64)>, String>> {
    type Kept = BTreeMap<String, Option<Result<Vec<(String, u64)>, String>>>;
    static KEPT: Mutex<Kept> = Mutex::new(BTreeMap::new());
    let mut g = KEPT.lock().expect("shops");
    if let Some(k) = g.get(item) {
        return k.clone();
    }
    g.insert(item.to_owned(), None);
    let (dir, item) = (dir.to_path_buf(), item.to_owned());
    std::thread::spawn(move || {
        let r = match crate::itemfinder::shops_for(&dir, &item) {
            Ok(it) if !it.shops.is_empty() => Ok(it.shops.iter().map(|s| (crate::itemfinder::short_place(&s.place), s.price)).collect()),
            Ok(_) => Err("nobody".to_owned()),
            Err(e) => Err(e.to_string()),
        };
        KEPT.lock().expect("shops").insert(item, Some(r));
    });
    None
}

// ---- The RES page and the app -------------------------------------------------------------------

pub fn publish(dir: &Path, snap: &mut Snapshot) {
    // Worked out aside: it goes through a lot of places and prices.
    #[derive(Default)]
    struct Out {
        at: Option<Instant>,
        key: String,
        busy: bool,
        v: Vec<(u16, Value)>,
    }
    static OUT: std::sync::LazyLock<Mutex<Out>> = std::sync::LazyLock::new(Default::default);
    let text = |i| match snap.get(i) { Value::Str(s) => s.clone(), _ => String::new() };
    let contract = if matches!(snap.get(id::HAS_CONTRACT), Value::Bool(true)) { text(id::CONTRACT_TITLE) } else { String::new() };
    let body = text(id::LOC_BODY);
    let key = format!("{contract}|{body}");
    let mut g = OUT.lock().expect("gathering out");
    if !g.busy && (g.key != key || g.at.is_none_or(|t| t.elapsed().as_secs() >= 10) || *STALE.lock().expect("gathering stale")) {
        *STALE.lock().expect("gathering stale") = false;
        (g.busy, g.at, g.key) = (true, Some(Instant::now()), key);
        let dir = dir.to_path_buf();
        std::thread::spawn(move || {
            let v = crate::gamedata::current().map(|gd| fields(&work(&dir, &gd, &contract), &body)).unwrap_or_default();
            let mut g = OUT.lock().expect("gathering out");
            (g.v, g.busy) = (v, false);
        });
    }
    for (f, v) in &g.v {
        snap.put(*f, v.clone());
    }
}

fn fields(l: &List, body: &str) -> Vec<(u16, Value)> {
    // Too long: cut after a whole thing.
    let txt = |s: String| {
        let t = truncate_utf8(&s, 63);
        let t = if t.len() < s.len() { t.rfind(", ").filter(|i| *i > 30).map_or(t, |i| &t[..i]) } else { t };
        if t.is_empty() { Value::Absent } else { Value::Str(t.to_owned()) }
    };
    let here: Vec<(usize, String)> = l.from.iter().filter(|f| !body.is_empty() && f.1.iter().any(|s| s.key.starts_with("body:") && s.name.eq_ignore_ascii_case(body))).map(|f| (f.0, String::new())).collect();
    let mut out = vec![(id::GATH_SUM, txt(if l.totals.is_empty() { String::new() } else { format!("{}|{}|{}", l.done(), l.totals.len(), l.groups.len()) })), (id::GATH_HERE, txt(l.things(&here)))];
    for i in 0..3u16 {
        out.push((id::GATH_0 + i, txt(l.groups.get(usize::from(i)).map(|g| format!("{}{}|{}", g.full().replace('|', "/"), g.dist.map(|d| format!(", {}", crate::navcore::fmt_dist(d))).unwrap_or_default(), l.things(&g.items))).unwrap_or_default())));
    }
    out
}

/// For the app's card.
pub fn report(dir: &Path, contract: &str) -> J {
    let Some(gd) = crate::gamedata::current() else { return json!({"loaded": false}) };
    let l = work(dir, &gd, contract);
    let thing = |i: usize, how: &str| {
        let t = &l.totals[i];
        json!({"item": t.item, "n": amount(t.left, t.scu), "of": amount(t.n, t.scu), "how": how, "quality": t.quality, "seen": if t.seen > 0.0 { amount(t.seen, t.scu) } else { String::new() }})
    };
    json!({
        "loaded": true,
        "got": l.done(),
        "of": l.totals.len(),
        "entries": l.entries.iter().enumerate().map(|(i, (e, tracked))| { let p = l.part(&gd, e); json!({"key": e.key, "name": l.names[i], "n": e.n, "tracked": tracked, "got": p.0, "of": p.1}) }).collect::<Vec<_>>(),
        "places": l.groups.iter().map(|g| json!({"key": g.key, "name": g.name, "on": g.on, "system": g.system, "dist": g.dist.map(crate::navcore::fmt_dist), "items": g.items.iter().map(|(i, h)| thing(*i, h)).collect::<Vec<_>>()})).collect::<Vec<_>>(),
        "loot": l.loot.iter().map(|(a, n, v)| json!({"label": a, "near": n, "items": v.iter().map(|(i, h)| thing(*i, h)).collect::<Vec<_>>()})).collect::<Vec<_>>(),
        "rest": l.rest.iter().map(|i| thing(*i, "")).collect::<Vec<_>>(),
        "have": l.totals.iter().enumerate().filter(|t| t.1.left <= 0.0).map(|(i, _)| thing(i, "")).collect::<Vec<_>>(),
        "placed": crate::navigator::me().is_some(),
    })
}

/// From the app: a thing ticked, or places put on tonight's plan (all, or one by its key).
pub fn app_tick(dir: &Path, contract: &str, item: &str) {
    if let Some(gd) = crate::gamedata::current() {
        let l = work(dir, &gd, contract);
        if let Some(t) = l.totals.iter().find(|t| t.item == item) {
            tick(&gd, &l.entries, t);
        }
    }
}
pub fn to_plan(dir: &Path, contract: &str, key: Option<&str>) -> String {
    let Some(gd) = crate::gamedata::current() else { return String::new() };
    let l = work(dir, &gd, contract);
    let v: Vec<Stop> = l.groups.iter().filter(|g| key.is_none_or(|k| k == g.key)).map(|g| l.stop(g)).collect();
    if v.is_empty() { "Nothing on the list has a known place".into() } else { crate::tonight::add_stops(dir, v) }
}

// ---- By voice -------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Show,
    What,
    Here,
    Plan,
    Add(&'static str),
    Remove(&'static str),
}

pub fn ask(t: &str) -> Option<Ask> {
    match t {
        "what do i still need to gather" | "what do i need to gather" | "what do we still need to gather" | "what do we need to gather" | "what's left to gather" | "what is left to gather" | "where should i gather" | "where do i gather next" | "where should we gather" | "what should i gather" | "what am i gathering" | "what are we gathering" => return Some(Ask::What),
        "what can i gather here" | "what can we gather here" | "is there anything to gather here" | "is there anything on my list here" | "anything to gather here" | "what's on my list here" | "what do i need from here" => return Some(Ask::Here),
        _ => {}
    }
    let i = ["the gathering list", "my gathering list", "our gathering list", "gathering list"].iter().find_map(|n| t.find(n).map(|i| (i, n.len())))?;
    let (before, after) = (t[..i.0].trim(), t[i.0 + i.1..].trim());
    let leak = |s: &str| -> &'static str { Box::leak(s.trim().to_owned().into_boxed_str()) };
    if ["to the plan", "to my plan", "to tonight's plan", "on the plan", "on tonight's plan", "on my plan", "to our plan"].contains(&after) && ["add", "put", "send"].contains(&before) {
        return Some(Ask::Plan);
    }
    if !after.is_empty() && !["here", "say", "for me", "again"].contains(&after) {
        return None;
    }
    let part = |heads: &[&str], tails: &[&str]| tails.iter().find_map(|w| before.strip_suffix(w)).and_then(|b| heads.iter().find_map(|v| b.strip_prefix(v))).map(str::trim).filter(|x| !x.is_empty());
    if let Some(x) = part(&["add ", "put ", "include "], &[" to", " on", " onto"]) {
        return Some(Ask::Add(leak(x)));
    }
    if let Some(x) = part(&["take ", "remove ", "drop ", "delete "], &[" off", " from", " off of"]) {
        return Some(Ask::Remove(leak(x)));
    }
    match before {
        "" | "show" | "show me" | "open" | "display" | "bring up" | "pull up" if after.is_empty() => Some(Ask::Show),
        "what's on" | "what is on" | "what's left on" | "what is left on" | "read" | "read me" | "read out" | "go over" | "how's" | "what does" => Some(if after == "here" { Ask::Here } else { Ask::What }),
        "plan" | "plan a route for" | "route" => Some(Ask::Plan),
        _ => None,
    }
}

/// The blueprint or trade someone means: its key and name.
fn named(gd: &GameData, said: &str, among: Option<&[(Entry, bool)]>) -> Option<(String, String)> {
    let sq = crate::navigator::squash;
    let t = crate::voicecat::digits(said.strip_prefix("the ").or_else(|| said.strip_prefix("a ")).unwrap_or(said));
    let t = t.strip_suffix(" blueprint").or_else(|| t.strip_suffix(" trade")).unwrap_or(&t);
    let q = sq(t);
    if q.len() < 3 {
        return None;
    }
    let all = gd.wikelo.iter().map(|w| (w.key.clone(), w.title.clone())).chain(gd.recipes.iter().map(|r| (crate::makes::recipe_key(r), r.name.clone())));
    all.filter(|x| among.is_none_or(|l| l.iter().any(|e| e.0.key == x.0)))
        .filter_map(|x| {
            let n = sq(&x.1);
            let most = q.len() / 6;
            let class = if n == q { 0 } else if n.starts_with(&q) { 1 } else if n.contains(&q) { 2 } else if most > 0 && n.len().abs_diff(q.len()) <= most && crate::uexask::edits(&n, &q) <= most { 3 } else { return None };
            Some(((class, n.len()), x))
        })
        .min_by_key(|x| x.0)
        .map(|x| x.1)
}

pub fn answer(dir: &Path, a: Ask, contract: &str, body: &str) -> String {
    let Some(gd) = crate::gamedata::current() else { return "I haven't read the game's files yet, so I don't know what things take.".into() };
    if let Ask::Add(x) = a {
        return match named(&gd, x, None) {
            Some((k, n)) if listed(dir, &k) => format!("{n} is on the gathering list already."),
            Some((k, n)) => {
                set(dir, &k, 1);
                let l = work(dir, &gd, contract);
                let e = l.entries.iter().find(|e| e.0.key == k).map(|e| l.part(&gd, &e.0)).unwrap_or_default();
                format!("{n} is on the gathering list. {}", if e.0 == e.1 { "You have everything it takes.".to_owned() } else { format!("You have {} of the {} things it takes.", if e.0 == 0 { "none".to_owned() } else { e.0.to_string() }, e.1) })
            }
            None => format!("I don't know a blueprint or a trade called {x}."),
        };
    }
    let l = work(dir, &gd, contract);
    if l.entries.is_empty() {
        return "The gathering list is empty. Say: add, a blueprint or one of Wikelo's trades, to the gathering list.".into();
    }
    match a {
        Ask::Remove(x) => match named(&gd, x, Some(&l.entries)) {
            Some((k, n)) if listed(dir, &k) => {
                set(dir, &k, 0);
                format!("{n} is off the gathering list.")
            }
            Some((_, n)) => format!("{n} is only there because you track it."),
            None => format!("{x} isn't on the gathering list."),
        },
        Ask::Plan => format!("{}.", to_plan(dir, contract, None)),
        Ask::Here => {
            let here: Vec<(usize, String)> = l.from.iter().filter(|f| !body.is_empty() && f.1.iter().any(|s| s.key.starts_with("body:") && s.name.eq_ignore_ascii_case(body))).map(|f| (f.0, String::new())).collect();
            if body.is_empty() { "I don't know where we are yet.".into() } else if here.is_empty() { format!("Nothing on your list is found on {body}, as far as I know.") } else { format!("On {body}: {}.", l.things(&here)) }
        }
        _ => {
            let left = l.totals.len() - l.done();
            if left == 0 {
                return "You have everything on the gathering list.".into();
            }
            let mut o = format!("{} left to gather.", if left == 1 { "One thing is".to_owned() } else { format!("{} things are", cap(&crate::voicecat::number_words(left as u32))) });
            for g in l.groups.iter().take(3) {
                let few: Vec<(usize, String)> = g.items.iter().take(4).cloned().collect();
                let more = g.items.len() - few.len();
                let _ = write!(o, " {}: {}{}.", g.full(), l.things(&few), if more > 0 { format!(" and {more} more") } else { String::new() });
            }
            if l.groups.len() > 3 {
                let _ = write!(o, " And {} more places.", l.groups.len() - 3);
            }
            let other = l.rest.len() + l.loot.iter().map(|x| x.2.len()).sum::<usize>();
            if other > 0 {
                let _ = write!(o, " {} from loot, shops or rewards.", if other == 1 { "One comes".to_owned() } else { format!("{} come", cap(&crate::voicecat::number_words(other as u32))) });
            }
            o
        }
    }
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gamedata::{Recipe, Slot, WikeloTrade};

    fn gd() -> GameData {
        let slot = |m: &str, scu: f32, count: u32, q: u32| Slot { slot: "Part".into(), material: m.into(), scu, count, min_quality: q, ..Default::default() };
        GameData {
            recipes: vec![Recipe { name: "Ammo Box".into(), minutes: 1.0, slots: vec![slot("Iron", 0.5, 0, 0), slot("Iron", 0.25, 0, 300), slot("Hadanite", 0.0, 2, 0)] }],
            wikelo: vec![WikeloTrade { key: "w:1".into(), title: "Fun Skull Gun".into(), group: "G".into(), wants: vec![("Hadanite".into(), 5), ("Horn".into(), 20)], gives: vec![] }],
            ..Default::default()
        }
    }

    #[test]
    fn adds_up_what_everything_takes() {
        let e = |k: &str, n| (Entry { key: k.into(), n }, false);
        let seen = Seen::gather(vec![("Hadanite".into(), 4)], vec![("Iron".into(), 1.0)], vec![]);
        let v = totals(&gd(), &[e("make:Ammo Box", 3), e("w:1", 1)], &seen, &|_, _| None);
        let get = |n: &str| v.iter().find(|t| t.item == n).unwrap().clone();
        // Three boxes: 2.25 SCU of iron, 1 of it seen; 6 and 5 hadanite, 4 seen (once, not twice).
        assert_eq!((get("Iron").n, get("Iron").left, get("Iron").quality), (2.25, 1.25, 300));
        assert_eq!((get("Hadanite").n, get("Hadanite").left, get("Horn").left), (11.0, 7.0, 20.0));
        // Your own word on the trade's: its five are in, the box's six still go by what's seen.
        let v = totals(&gd(), &[e("make:Ammo Box", 3), e("w:1", 1)], &seen, &|k, i| (k == "w:1" && i == "Hadanite").then_some(5));
        assert_eq!(v.iter().find(|t| t.item == "Hadanite").unwrap().left, 2.0);
    }

    #[test]
    fn the_fewest_places() {
        let s = |k: &str, sys: &str, worth: f64, d: f64| Source { key: k.into(), name: k.into(), on: String::new(), system: sys.into(), how: "by hand".into(), worth, dist: Some(d) };
        let want = vec![
            (0, vec![s("daymar", "Stanton", 1.0, 1e9), s("wala", "Stanton", 0.9, 1e8)]),
            (1, vec![s("daymar", "Stanton", 0.8, 1e9)]),
            (2, vec![s("monox", "Pyro", 1.0, 0.0), s("daymar", "Stanton", 0.1, 1e9)]),
            (3, vec![]),
        ];
        let g = group(&want, "Stanton");
        // Two at Daymar rather than one each; a tenth of what Monox has isn't worth stopping for.
        assert_eq!(g.iter().map(|g| (g.key.as_str(), g.items.iter().map(|i| i.0).collect::<Vec<_>>())).collect::<Vec<_>>(), [("daymar", vec![0, 1]), ("monox", vec![2])]);
    }

    #[test]
    fn asked_for() {
        let f = |t: &str| ask(&crate::voice::fold(t, "computer"));
        for (t, a) in [
            ("Show me the gathering list", Ask::Show),
            ("What's on my gathering list?", Ask::What),
            ("What do I still need to gather?", Ask::What),
            ("What can I gather here?", Ask::Here),
            ("Add the gathering list to tonight's plan", Ask::Plan),
            ("Add Fun Skull Gun to the gathering list", Ask::Add("fun skull gun")),
            ("Take the LifeGuard refill off the gathering list", Ask::Remove("the lifeguard refill")),
        ] {
            assert_eq!(f(t), Some(a), "{t}");
        }
        for t in ["show my shopping list", "gather the crew", "what's the gathering list's name", "add Area 18 to the plan"] {
            assert_eq!(f(t), None, "{t}");
        }
        let g = gd();
        assert_eq!(named(&g, "the fun skull gun trade", None).unwrap().0, "w:1");
        assert_eq!(named(&g, "amo box", None).unwrap().0, "make:Ammo Box");
        assert_eq!(named(&g, "polaris", None), None);
    }

    /// With the real files: GD, SS_STARMAP, SS_UEX, SS_PRICES. Prints the list and the answers.
    #[test]
    #[ignore = "needs the game's and StarMap's files"]
    fn a_real_list() {
        let v = |k: &str| std::env::var(k).unwrap();
        let read = |k: &str| serde_json::from_slice::<J>(&std::fs::read(v(k)).unwrap()).unwrap();
        *crate::gamedata::GAME.lock().unwrap() = Some(std::sync::Arc::new(serde_json::from_value(read("GD")).unwrap()));
        crate::starmap::from_folder(Path::new(&v("SS_STARMAP")));
        crate::trade::set_market(crate::trade::Market { terminals: read("SS_UEX")["data"].as_array().unwrap().clone(), prices: read("SS_PRICES")["data"].as_array().unwrap().clone(), ..Default::default() });
        let dir = std::env::temp_dir().join(format!("ss-gather-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        {
            let at = crate::navigator::spot(&crate::navigator::place_said("area 18").unwrap().0).unwrap();
            let mut w = crate::navigator::VIEW.lock().unwrap();
            (w.pos, w.system) = (Some(at.1), at.0);
        }
        let say = |q: &str| {
            let Some((_, crate::voice::Cmd::Gather(a))) = crate::voice::command_by_text(q, "computer") else { panic!("{q}") };
            println!("- {q}\n  {}", answer(&dir, a, "", "Daymar"));
        };
        for q in v("ASK").split(';') {
            say(q);
        }
        let now = Now::default();
        let t = Instant::now();
        let mut n = 0;
        for (op, arg) in v("ROWS").split(',').map(|x| { let (a, b) = x.split_once(':').unwrap(); (a.parse().unwrap(), b.parse().unwrap()) }) {
            let o = lines(&dir, op, arg, &now);
            println!("==== {op}:{arg} {} bytes, {:?}\n{o}", o.len(), t.elapsed());
            if let Ok(d) = std::env::var("OUT") {
                let tex = crate::roommap::words_for_panel(14, format!("S\t9\t{arg}\n{o}"));
                std::fs::write(format!("{d}/gath{n}.bin"), crate::planet::payloads(&tex).iter().flat_map(|p| p[10..].to_vec()).collect::<Vec<u8>>()).unwrap();
            }
            n += 1;
        }
        println!("{:?}", fields(&work(&dir, &crate::gamedata::current().unwrap(), ""), "Daymar"));
        println!("{}", report(&dir, ""));
    }
}
