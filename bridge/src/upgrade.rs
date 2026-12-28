//! "What should I upgrade?": your ship's fitted components, what else fits each slot, what shops
//! and players sell of it, and which of those are worth it by their figures.
//!
//! What's fitted: the ship's factory loadout from the game's files, with what you've changed in
//! the game's loadout manager since (Game.log lists each part it takes off and puts on). Figures
//! are the game files' own. Prices are UEX's (uexcorp.space): its shop prices and its players'
//! marketplace, fetched whole, so nothing about you or your ship is sent.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value as J;

use crate::gamedata::{GameData, PartStats, VehicleFiles};
use crate::uexask::{money, num, text, Card};

// ---- What's fitted ----------------------------------------------------------------------------------

/// One save in the game's loadout manager: what came off and what went on, and at which port.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Change {
    /// The log's time, "2026-12-17T00:19:23.543Z" (they sort as they are).
    pub at: String,
    pub off: Vec<(String, String)>,
    pub on: Vec<(String, String)>,
}

#[derive(Default, Serialize, Deserialize)]
struct Book {
    read: HashSet<String>,
    changes: Vec<Change>,
}

fn field<'a>(l: &'a str, k: &str) -> Option<&'a str> {
    let i = l.find(k)? + k.len();
    Some(&l[i..i + l[i..].find(']')?])
}

/// The loadout saves in a log.
pub fn changes_in(log: &str) -> Vec<Change> {
    let mut out: BTreeMap<(String, String), Change> = BTreeMap::new();
    for l in log.lines() {
        let Some(i) = l.find("> ") else { continue };
        let rest = l[i + 2..].trim_start();
        let on = rest.starts_with("Attach EntityId[");
        if !on && !rest.starts_with("Detach EntityId[") {
            continue;
        }
        let (Some(class), Some(ship), Some(port)) = (field(rest, "EntityClass["), field(rest, "Parent["), field(rest, "Port[")) else { continue };
        let at = l[..i].trim_start_matches('<').to_owned();
        let c = out.entry((at.clone(), ship.to_owned())).or_insert_with(|| Change { at, ..Default::default() });
        let e = (port.to_lowercase(), class.to_lowercase());
        if on { c.on.push(e) } else { c.off.push(e) }
    }
    out.into_values().collect()
}

fn book_file(dir: &Path) -> PathBuf {
    dir.join("fitted.json")
}

/// Every loadout save the logs still hold, oldest first. Each older log is read once.
fn changes(dir: &Path, channels: &[PathBuf]) -> Vec<Change> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _one = LOCK.lock().expect("fitted");
    let mut b: Book = std::fs::read_to_string(book_file(dir)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut new = false;
    for d in channels {
        for p in std::fs::read_dir(d.join("logbackups")).into_iter().flatten().flatten().map(|e| e.path()) {
            let name = p.file_name().and_then(|x| x.to_str()).unwrap_or("").to_owned();
            if !name.ends_with(".log") || b.read.contains(&name) {
                continue;
            }
            if let Ok(t) = std::fs::read(&p) {
                b.changes.extend(changes_in(&String::from_utf8_lossy(&t)));
                b.read.insert(name);
                new = true;
            }
        }
    }
    b.changes.sort_by(|x, y| x.at.cmp(&y.at));
    b.changes.dedup();
    if new {
        if let Ok(t) = serde_json::to_string(&b) {
            let _ = std::fs::write(book_file(dir), t);
        }
    }
    // This session's, which goes on growing.
    let mut all = b.changes;
    for d in channels {
        if let Ok(t) = std::fs::read(d.join("Game.log")) {
            all.extend(changes_in(&String::from_utf8_lossy(&t)));
        }
    }
    all.sort_by(|x, y| x.at.cmp(&y.at));
    all.dedup();
    all
}

/// A ship's slots as they are now: the factory's, with your changes. How many slots differ.
///
/// The log names the ship only by a number, so a change is this ship's when the parts taken off
/// are ones it had there.
pub fn fitted(v: &VehicleFiles, parts: &HashMap<String, PartStats>, changes: &[Change]) -> (Vec<(String, String)>, usize) {
    let mut now = v.slots.clone();
    let leaf = |p: &str| p.rsplit('/').next().unwrap_or(p).to_lowercase();
    for c in changes {
        let off: Vec<&(String, String)> = c.off.iter().filter(|(_, k)| parts.contains_key(k)).collect();
        if off.is_empty() {
            continue;
        }
        let mut trial = now.clone();
        let mut used: Vec<usize> = Vec::new();
        let all = off.iter().all(|(port, class)| {
            let i = (0..trial.len()).find(|&i| !used.contains(&i) && leaf(&trial[i].0) == *port && trial[i].1 == *class);
            if let Some(i) = i {
                used.push(i);
                if let Some((_, on)) = c.on.iter().find(|(p, k)| p == port && parts.contains_key(k)) {
                    trial[i].1.clone_from(on);
                }
            }
            i.is_some()
        });
        if all {
            now = trial;
        }
    }
    let n = now.iter().zip(&v.slots).filter(|(a, b)| a.1 != b.1).count();
    (now, n)
}

/// `fitted` for the app's loadout lab.
pub fn fitted_now(dir: &Path, gd: &GameData, v: &VehicleFiles) -> (Vec<(String, String)>, usize) {
    let mut dirs = crate::passphrase::channel_dirs(None);
    if let Some(d) = crate::gamedata::p4k_path().and_then(|p| p.parent().map(Path::to_path_buf)) {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    fitted(v, &gd.parts, &changes(dir, &dirs))
}

// ---- The question -----------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Want {
    /// The kinds asked about; none for "anything".
    pub kinds: Vec<&'static str>,
    /// What for: "" the most of what it does, "quiet" smaller signatures, "far" quantum fuel, "quick" spool.
    pub goal: &'static str,
    /// The most to pay for one part.
    pub budget: Option<f64>,
    /// What's fitted, not what to change.
    pub just_list: bool,
    /// The words, for a ship's name among them.
    pub said: String,
}

const KIND_WORDS: &[(&str, &[&str])] = &[
    ("Shield", &["shield", "shields", "shielding"]),
    ("QuantumDrive", &["quantum", "qd", "jump drive"]),
    ("PowerPlant", &["power plant", "power plants", "powerplant", "powerplants", "reactor", "power"]),
    ("Cooler", &["cooler", "coolers", "cooling"]),
    ("WeaponGun", &["gun", "guns", "weapon", "weapons", "cannon", "cannons", "repeater", "repeaters", "gatling", "gatlings", "firepower", "dps"]),
    ("Missile", &["missile", "missiles", "torpedo", "torpedoes"]),
    ("Radar", &["radar", "radars"]),
];

/// Kinds compared when nobody says which, in the order they matter to most ships.
const GENERAL: &[&str] = &["Shield", "WeaponGun", "QuantumDrive", "PowerPlant", "Cooler"];

fn has(t: &str, w: &str) -> bool {
    format!(" {t} ").contains(&format!(" {w} "))
}

fn number_after(t: &str) -> Option<f64> {
    let w: Vec<&str> = t.split_whitespace().collect();
    let i = w.iter().position(|x| ["under", "below", "budget", "than", "within"].contains(x))?;
    let mut n: Option<f64> = None;
    for x in w[i + 1..].iter().take(8) {
        let (num, tail) = x.split_at(x.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(x.len()));
        let word = match *x {
            "half" => Some(0.5),
            "a" | "one" | "an" => Some(1.0),
            "two" => Some(2.0),
            "three" => Some(3.0),
            "five" => Some(5.0),
            "ten" => Some(10.0),
            "twenty" => Some(20.0),
            "fifty" => Some(50.0),
            "hundred" => Some(n.unwrap_or(1.0) * 100.0),
            "thousand" | "k" | "grand" => return Some(n.unwrap_or(1.0) * 1e3),
            "million" | "mil" | "m" => return Some(n.unwrap_or(1.0) * 1e6),
            _ => None,
        };
        if let Ok(v) = num.parse::<f64>() {
            match tail {
                "k" => return Some(v * 1e3),
                "m" | "mil" => return Some(v * 1e6),
                _ => n = Some(v),
            }
        } else if let Some(v) = word {
            // "half a million": the "a" doesn't undo the half.
            if !(matches!(*x, "a" | "an") && n.is_some()) {
                n = Some(v);
            }
        }
    }
    n.filter(|v| *v >= 1000.0)
}

/// What's asked about upgrades, if that's what it is.
pub fn ask(said: &str) -> Option<Want> {
    let t: String = said.to_lowercase().replace(',', "").chars().map(|c| if c.is_alphanumeric() || c == '.' || c == '\'' { c } else { ' ' }).collect::<String>();
    let t = t.split_whitespace().map(|w| w.trim_end_matches('.')).collect::<Vec<_>>().join(" ");
    // Other things that get upgraded.
    if ["firmware", "app", "starscreen", "software", "bridge", "armor", "armour", "helmet", "suit", "undersuit", "rifle", "pistol", "backpack", "multitool", "fps", "hangar", "insurance", "ship to", "pledge"].iter().any(|w| has(&t, w)) {
        return None;
    }
    let kinds: Vec<&'static str> = KIND_WORDS.iter().filter(|(_, w)| w.iter().any(|x| has(&t, x))).map(|(k, _)| *k).collect();
    let loadout = ["loadout", "load out", "loadouts", "components", "component", "parts"].iter().any(|w| has(&t, w));
    let upgrade = ["upgrade", "upgrades", "upgrading"].iter().any(|w| has(&t, w));
    let better = ["better", "best", "faster", "stronger", "improve", "improved", "swap", "replace", "replacement", "suggest", "recommend", "quieter", "stealthier", "bigger"].iter().any(|w| has(&t, w));
    let what = ["what", "what's", "whats", "which", "list", "show", "tell"].iter().any(|w| has(&t, w));
    let mine = ["my", "i", "me", "this ship", "the ship", "our", "we"].iter().any(|w| has(&t, w));
    let fit = ["have", "fitted", "installed", "equipped", "running", "got", "in my", "on my", "what's my", "whats my", "what is my"].iter().any(|w| has(&t, w));
    // "Set power to weapons", "what's my quantum fuel", "raise shields" are other things entirely.
    let state = ["fuel", "status", "level", "percent", "down", "up", "power to", "set", "raise", "lower", "charge", "holding", "health", "left", "calibrate", "spool"].iter().any(|w| has(&t, w));
    let just_list = !upgrade && !better && what && mine && fit && !state && (loadout || (!kinds.is_empty() && kinds != ["PowerPlant"]));
    // "How can I make my ship stealthier?", "what quantum drive should I get?"
    let quieter = has(&t, "ship") && ["stealthier", "stealthy", "quieter"].iter().any(|w| has(&t, w)) && ["make", "how", "get"].iter().any(|w| has(&t, w));
    let which = what && !kinds.is_empty() && has(&t, "should") && ["get", "buy", "fit", "use", "install"].iter().any(|w| has(&t, w)) && !state;
    let asks = upgrade || quieter || which || just_list || (better && (loadout || !kinds.is_empty()) && !state && (mine || what || has(&t, "should") || has(&t, "suggest") || has(&t, "recommend")));
    if !asks {
        return None;
    }
    let goal = if ["stealth", "stealthy", "stealthier", "quiet", "quieter", "signature", "signatures"].iter().any(|w| has(&t, w)) {
        "quiet"
    } else if ["range", "further", "farther", "efficient", "efficiency", "economical"].iter().any(|w| has(&t, w)) {
        "far"
    } else {
        ""
    };
    let mut kinds = kinds;
    if kinds.is_empty() {
        if ["dogfight", "dogfighting", "combat", "fighting", "bounty", "bounties", "pvp"].iter().any(|w| has(&t, w)) {
            kinds = vec!["WeaponGun", "Shield"];
        } else if goal == "far" || has(&t, "faster") || has(&t, "travel") {
            kinds = vec!["QuantumDrive"];
        }
    }
    Some(Want { kinds, goal, budget: number_after(&t), just_list, said: t })
}

/// The last question, so "what about the coolers?" goes on with it.
static LAST: Mutex<Option<(Instant, Want, String)>> = Mutex::new(None);

/// The question, or one that goes on from the last ("and the shields?", "anything cheaper?").
pub fn ask_on(said: &str) -> Option<Want> {
    if let Some(w) = ask(said) {
        return Some(w);
    }
    let g = LAST.lock().expect("upgrade");
    let (at, last, _) = g.as_ref()?;
    if at.elapsed() > Duration::from_secs(120) {
        return None;
    }
    let t = said.to_lowercase().replace(['?', '.', ',', '!'], " ");
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let kinds: Vec<&'static str> = KIND_WORDS.iter().filter(|(_, w)| w.iter().any(|x| has(&t, x))).map(|(k, _)| *k).collect();
    let on = ["what about", "how about", "and the", "and my", "and"].iter().any(|p| t == *p || t.starts_with(&format!("{p} ")));
    if on && !kinds.is_empty() && t.split_whitespace().count() <= 7 {
        return Some(Want { kinds, said: last.said.clone(), budget: number_after(&t).or(last.budget), goal: last.goal, just_list: last.just_list });
    }
    if !last.just_list && (has(&t, "cheaper") || has(&t, "less expensive")) {
        let budget = number_after(&t).or_else(|| SPOKEN.lock().expect("spoken").map(|p| p * 0.6));
        return Some(Want { budget, ..last.clone() });
    }
    None
}
/// The dearest part last suggested, for "anything cheaper?".
static SPOKEN: Mutex<Option<f64>> = Mutex::new(None);

// ---- What's for sale ----------------------------------------------------------------------------------

/// One place to get a part: a shop, or a player's listing.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub price: f64,
    pub place: String,
    pub system: String,
    pub player: bool,
}

#[derive(Default)]
pub struct Goods {
    /// Part name (lowercase) -> its offers, shops first and cheapest first.
    pub offers: HashMap<String, Vec<Offer>>,
}

/// UEX's shop prices, terminals and marketplace, put together.
pub fn goods(prices: &[J], terminals: &[J], market: &[J], names: &HashSet<String>) -> Goods {
    let place: HashMap<i64, (String, String)> = terminals
        .iter()
        .filter_map(|t| {
            let at = ["space_station_name", "city_name", "planet_name"].iter().map(|k| text(t, k)).find(|s| !s.is_empty()).unwrap_or("");
            let name = if text(t, "nickname").is_empty() { text(t, "name") } else { text(t, "nickname") };
            Some((t["id"].as_i64()?, (if at.is_empty() || at.split_whitespace().any(|w| w.len() > 3 && name.contains(w)) { name.to_owned() } else { format!("{name} ({at})") }, text(t, "star_system_name").to_owned())))
        })
        .collect();
    let mut g = Goods::default();
    let mut by_item: HashMap<i64, String> = HashMap::new();
    for p in prices {
        let n = text(p, "item_name").to_lowercase();
        if !names.contains(&n) {
            continue;
        }
        if let Some(i) = p["id_item"].as_i64() {
            by_item.insert(i, n.clone());
        }
        let price = num(p, "price_buy");
        if price > 0.0 {
            let (at, system) = p["id_terminal"].as_i64().and_then(|i| place.get(&i).cloned()).unwrap_or_else(|| (text(p, "terminal_name").to_owned(), String::new()));
            g.offers.entry(n).or_default().push(Offer { price, place: at, system, player: false });
        }
    }
    for l in market {
        if text(l, "operation") != "sell" || text(l, "currency") != "UEC" || num(l, "is_sold_out") > 0.0 || num(l, "price") < 1000.0 {
            continue;
        }
        let known = l["id_item"].as_i64().and_then(|i| by_item.get(&i).cloned());
        if let Some(n) = known.or_else(|| titled(text(l, "title"), names)) {
            g.offers.entry(n).or_default().push(Offer { price: num(l, "price"), place: text(l, "location").to_owned(), system: String::new(), player: true });
        }
    }
    for v in g.offers.values_mut() {
        v.sort_by(|a, b| a.player.cmp(&b.player).then(a.price.total_cmp(&b.price)));
    }
    g
}

/// The component a listing's title is for: its name in whole words, and nothing that makes it
/// something else ("Atzkav Mirage Sniper Rifle" isn't the Mirage shield).
fn titled(title: &str, names: &HashSet<String>) -> Option<String> {
    let t: String = title.to_lowercase().chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '\'' | '"') { c } else { ' ' }).collect();
    let w: Vec<&str> = t.split_whitespace().collect();
    const OTHER: &[&str] = &["armor", "armour", "set", "helmet", "core", "legs", "arms", "backpack", "undersuit", "rifle", "pistol", "smg", "lmg", "shotgun", "sniper", "knife", "paint", "skin", "livery", "telescopic", "scope", "magazine", "bit", "bits", "kit", "ship", "suit", "jacket"];
    if w.iter().any(|x| OTHER.contains(x) || x.starts_with("compensator")) {
        return None;
    }
    let joined = format!(" {} ", w.join(" "));
    names.iter().filter(|n| n.len() > 2 && joined.contains(&format!(" {n} "))).max_by_key(|n| n.len()).cloned()
}

static GOODS: Mutex<Option<(Instant, Goods)>> = Mutex::new(None);

fn load(names: &HashSet<String>) -> Result<()> {
    if GOODS.lock().expect("goods").as_ref().is_some_and(|(t, _)| t.elapsed() < Duration::from_secs(1200)) {
        return Ok(());
    }
    let (p, t, m) = std::thread::scope(|s| {
        let t = s.spawn(|| crate::uexask::get("terminals?type=item"));
        let m = s.spawn(|| crate::uexask::get("marketplace_listings"));
        (crate::uexask::get("items_prices_all"), t.join(), m.join())
    });
    let part = |r: std::thread::Result<Result<Vec<J>>>| r.ok().and_then(Result::ok).unwrap_or_default();
    // The shops' prices are what it can't do without.
    let g = goods(&p?, &part(t), &part(m), names);
    *GOODS.lock().expect("goods") = Some((Instant::now(), g));
    Ok(())
}

/// The best buys for a ship in general, from the prices already here. None while they're being
/// fetched (in the background, the first time); an error once when they didn't come.
pub fn picks_now(slots: &[(String, String)], gd: &GameData, here: &str) -> Option<Result<Vec<Pick>, String>> {
    static FETCHING: Mutex<(bool, Option<String>)> = Mutex::new((false, None));
    let fresh = GOODS.lock().expect("goods").as_ref().is_some_and(|(t, _)| t.elapsed() < Duration::from_secs(1200));
    {
        let mut f = FETCHING.lock().expect("fetching");
        if !fresh && !f.0 {
            if let Some(e) = f.1.take() {
                return Some(Err(e));
            }
            f.0 = true;
            let names: HashSet<String> = gd.parts.values().map(|p| p.name.to_lowercase()).collect();
            std::thread::spawn(move || {
                let e = load(&names).err().map(|e| format!("{e:#}"));
                if let Some(e) = &e {
                    tracing::info!("part prices: {e}");
                }
                *FETCHING.lock().expect("fetching") = (false, e);
            });
        }
    }
    // (Old prices do while the new ones come.)
    let g = GOODS.lock().expect("goods");
    g.as_ref().map(|(_, g)| Ok(picks(slots, &gd.parts, g, &Want::default(), here)))
}

// ---- What's worth it ----------------------------------------------------------------------------------

/// The figure that matters for a kind (more is better), and what it's called.
fn merit(p: &PartStats, goal: &str) -> Option<(f64, &'static str)> {
    let quiet = p.em + p.ir;
    if goal == "quiet" && quiet > 0.0 && p.kind != "Missile" {
        return Some((1.0 / quiet, "quieter"));
    }
    let (v, w) = match p.kind.as_str() {
        "Shield" => (p.shield_hp, "stronger"),
        "PowerPlant" => (p.power_gen, "more power"),
        "Cooler" => (p.coolant, "more cooling"),
        "QuantumDrive" if goal == "far" => (if p.qd_fuel > 0.0 { 1.0 / p.qd_fuel } else { 0.0 }, "further on a tank"),
        "QuantumDrive" => (p.qd_speed, "faster"),
        "WeaponGun" => (p.dps, "more damage"),
        "Missile" => (p.hit, "more damage"),
        _ => return None,
    };
    (v > 0.0).then_some((v, w))
}

/// What the part does besides, at least this much of what it did, for a quieter one.
fn strength(p: &PartStats) -> f64 {
    merit(p, "").map_or(0.0, |m| m.0)
}

#[derive(Clone, Debug)]
pub struct Pick {
    pub kind: String,
    pub size: u8,
    pub count: usize,
    pub now: String,
    pub new: String,
    /// How much better, 0.35 for 35%, and in what.
    pub gain: f64,
    pub what: &'static str,
    pub offer: Offer,
    /// Power segments more (or less) that each draws.
    pub draw: f64,
    /// Ballistic where the old gun was energy: its ammo runs out.
    pub ammo: bool,
}

pub fn spoken_kind(kind: &str, n: usize) -> &'static str {
    match (kind, n) {
        ("Shield", 1) => "shield",
        ("Shield", _) => "shields",
        ("PowerPlant", 1) => "power plant",
        ("PowerPlant", _) => "power plants",
        ("Cooler", 1) => "cooler",
        ("Cooler", _) => "coolers",
        ("QuantumDrive", _) => "quantum drive",
        ("WeaponGun", 1) => "gun",
        ("WeaponGun", _) => "guns",
        ("Missile", _) => "missiles",
        ("Radar", _) => "radar",
        _ => "part",
    }
}

/// The best buys for a ship: for each kind and size fitted, the best part a shop sells, and the
/// best a player does when that's better still. Biggest gains first, a kind at a time.
pub fn picks(slots: &[(String, String)], parts: &HashMap<String, PartStats>, goods: &Goods, want: &Want, here: &str) -> Vec<Pick> {
    let kinds: Vec<&str> = if want.kinds.is_empty() { GENERAL.to_vec() } else { want.kinds.clone() };
    // The same part in several slots is one change.
    let mut have: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, c) in slots {
        *have.entry(c.as_str()).or_default() += 1;
    }
    let mut out: Vec<Pick> = Vec::new();
    for (class, count) in have {
        let Some(p) = parts.get(class) else { continue };
        if !kinds.contains(&p.kind.as_str()) {
            continue;
        }
        let Some((base, what)) = merit(p, want.goal) else { continue };
        let mut seen: HashSet<&str> = HashSet::new();
        let (mut shop, mut player): (Option<Pick>, Option<Pick>) = (None, None);
        for q in parts.values().filter(|q| q.kind == p.kind && q.size == p.size && !q.name.eq_ignore_ascii_case(&p.name)) {
            let Some((m, _)) = merit(q, want.goal) else { continue };
            let gain = m / base - 1.0;
            if gain < 0.04 || (want.goal == "quiet" && strength(q) < 0.8 * strength(p)) {
                continue;
            }
            // Mass drivers and scatterguns read well on paper and fight nothing like what they'd replace.
            if q.kind == "WeaponGun" && (q.reach < p.reach * 0.6 || (q.damage == "distortion") != (p.damage == "distortion")) {
                continue;
            }
            let Some(offers) = goods.offers.get(&q.name.to_lowercase()) else { continue };
            let _ = seen.insert(&q.name);
            for from_player in [false, true] {
                let o = offers
                    .iter()
                    .filter(|o| o.player == from_player && want.budget.is_none_or(|b| o.price <= b))
                    // A shop in this system, when there is one; then the cheapest.
                    .min_by(|a, b| (!here.is_empty() && !a.player && a.system != here).cmp(&(!here.is_empty() && !b.player && b.system != here)).then(a.price.total_cmp(&b.price)));
                let Some(o) = o else { continue };
                let best = if from_player { &mut player } else { &mut shop };
                if best.as_ref().is_none_or(|b| gain > b.gain + 0.005 || ((gain - b.gain).abs() <= 0.005 && o.price < b.offer.price)) {
                    *best = Some(Pick { kind: p.kind.clone(), size: p.size, count, now: p.name.clone(), new: q.name.clone(), gain, what, offer: o.clone(), draw: q.power_draw - p.power_draw, ammo: q.damage == "physical" && p.damage == "energy" });
                }
            }
        }
        // A player's only when it beats the shops' best by enough to be worth the bother.
        let player = player.filter(|b| shop.as_ref().is_none_or(|a| b.gain > a.gain + 0.08));
        out.extend(shop);
        out.extend(player);
    }
    out.sort_by(|a, b| b.gain.total_cmp(&a.gain));
    if want.kinds.is_empty() {
        // Each kind's best shop part first, so one kind's sizes don't fill the list.
        let mut kinds_in: HashSet<String> = HashSet::new();
        let (first, rest): (Vec<Pick>, Vec<Pick>) = out.into_iter().partition(|p| !p.offer.player && kinds_in.insert(p.kind.clone()));
        out = first;
        out.extend(rest);
    }
    out
}

pub fn percent(p: &Pick) -> String {
    if p.what == "quieter" {
        return format!("{:.0} percent smaller signature", (1.0 - 1.0 / (1.0 + p.gain)) * 100.0);
    }
    if p.gain >= 1.5 { format!("{:.1} times the {}", 1.0 + p.gain, noun(p.what)) } else { format!("{:.0} percent {}", p.gain * 100.0, p.what) }
}
fn noun(what: &str) -> &str {
    match what {
        "stronger" => "strength",
        "more power" => "power",
        "more cooling" => "cooling",
        "faster" => "speed",
        "further on a tank" => "range",
        _ => "damage",
    }
}

/// A price as she says it: "84 thousand", "1.2 million".
fn say_price(n: f64) -> String {
    if n >= 1e6 {
        let m = (n / 1e5).round() / 10.0;
        if m.fract() == 0.0 { format!("{m:.0} million") } else { format!("{m:.1} million") }
    } else if n >= 1e4 {
        format!("{:.0} thousand", n / 1e3)
    } else {
        money(n)
    }
}

fn count_word(n: usize) -> String {
    ["no", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"].get(n).map_or_else(|| n.to_string(), |s| (*s).to_owned())
}

/// The ship the question names, or none: the most of a name's words, whole words only.
/// Said by its family ("my Hornet"), it's `yours` when that's one of them.
pub fn named_ship<'a>(gd: &'a HashMap<String, VehicleFiles>, said: &str, yours: &str) -> Option<(&'a String, &'a VehicleFiles)> {
    let clean = |s: &str| -> Vec<String> { s.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>().split_whitespace().map(str::to_owned).collect() };
    let q = clean(said);
    // Words that are makers, or everyday ones: not enough to know a ship by.
    const LOOSE: &[&str] = &["mk", "i", "ii", "iii", "iv", "the", "a", "of", "c", "rsi", "aegis", "anvil", "drake", "misc", "crusader", "origin", "argo", "esperia", "gatac", "aopoa", "mirai", "consolidated", "outland", "kruger", "greycat", "tumbril", "banu", "vanduul", "best", "edition", "executive"];
    let score = |v: &VehicleFiles| {
        let n = clean(&v.name);
        let hit = n.iter().filter(|w| q.contains(w)).count();
        let real = n.iter().any(|w| q.contains(w) && !LOOSE.contains(&w.as_str()) && (w.len() > 2 || w.chars().any(|c| c.is_ascii_digit())));
        (real, hit, n.len())
    };
    gd.iter()
        .filter(|(_, v)| !v.slots.is_empty() && !v.name.is_empty())
        .filter(|(_, v)| score(v).0)
        .max_by_key(|(c, v)| {
            let (_, hit, len) = score(v);
            (hit, v.name.eq_ignore_ascii_case(yours), std::cmp::Reverse(len), std::cmp::Reverse(c.len()), std::cmp::Reverse((*c).clone()))
        })
}

/// A ship by its whole name: the plain one of its variants (the files have more than one).
pub fn ship_called<'a>(gd: &'a HashMap<String, VehicleFiles>, name: &str) -> Option<(&'a String, &'a VehicleFiles)> {
    gd.iter().filter(|(_, v)| !v.slots.is_empty() && v.name.eq_ignore_ascii_case(name)).min_by_key(|(c, _)| (c.len(), (*c).clone()))
}

/// What's fitted, in a sentence, and the card.
fn listing(name: &str, slots: &[(String, String)], parts: &HashMap<String, PartStats>, want: &Want) -> (String, Option<Card>) {
    let kinds: Vec<&str> = if want.kinds.is_empty() { vec!["Shield", "QuantumDrive", "PowerPlant", "Cooler", "WeaponGun"] } else { want.kinds.clone() };
    let (mut say, mut rows) = (Vec::new(), Vec::new());
    for k in kinds {
        let mut n: BTreeMap<(&str, u8), usize> = BTreeMap::new();
        for p in slots.iter().filter_map(|(_, c)| parts.get(c)).filter(|p| p.kind == k) {
            *n.entry((p.name.as_str(), p.size)).or_default() += 1;
        }
        if n.is_empty() {
            continue;
        }
        let list: Vec<String> = n.iter().map(|((p, _), c)| if *c == 1 { format!("{} {p}", if p.starts_with(['A', 'E', 'I', 'O']) { "an" } else { "a" }) } else { format!("{} {p}", count_word(*c)) }).collect();
        say.push(format!("{}: {}", spoken_kind(k, 2), list.join(", ")));
        rows.extend(n.iter().map(|((p, s), c)| format!("{} S{s}|{c} x {p}", cap(spoken_kind(k, *c)))));
    }
    if say.is_empty() {
        return (format!("I don't see any of those on the {name}."), None);
    }
    rows.truncate(12);
    (format!("Your {name} has {}.", say.join("; ")), Some((format!("{name} loadout"), "What's fitted".into(), rows, "The game's files and your Game.log".into())))
}

pub fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().collect::<String>() + c.as_str())
}

/// The suggestions in words, and the card.
pub fn tell(name: &str, picks: &[Pick], want: &Want, changed: usize) -> (String, Option<Card>) {
    let kind = if want.kinds.len() == 1 { spoken_kind(want.kinds[0], 2) } else { "parts" };
    if want.kinds == ["Radar"] {
        return ("The game's files don't give a figure I could rank radars by, so I won't guess at one.".into(), None);
    }
    let within = want.budget.map(|b| format!(" for under {}", say_price(b))).unwrap_or_default();
    if picks.is_empty() {
        return (format!("I don't see any better {kind} for the {name} on sale{within}. What you have is as good as the shops and the marketplace offer."), None);
    }
    let one = |p: &Pick, first: bool| {
        let each = if p.count > 1 { " each" } else { "" };
        let at = if p.offer.player {
            format!("a player on the UEX marketplace wants {} aUEC{each}{}", say_price(p.offer.price), if p.offer.place.is_empty() { String::new() } else { format!(", at {}", p.offer.place) })
        } else {
            format!("{} aUEC{each} at {}{}", say_price(p.offer.price), p.offer.place, if p.offer.system.is_empty() { String::new() } else { format!(", {}", p.offer.system) })
        };
        let from = if p.count > 1 { format!("your {} {} {}", count_word(p.count), p.now, spoken_kind(&p.kind, p.count)) } else { format!("your {} {}", p.now, spoken_kind(&p.kind, 1)) };
        // What it costs in power, when that's a whole segment or more.
        let draw = if p.draw * p.count as f64 >= 1.0 { format!(" It draws {:.0} more power{}.", (p.draw * p.count as f64).round(), if p.count > 1 { " in all" } else { "" }) } else { String::new() };
        let ammo = if p.ammo { " It's ballistic, so it can run dry." } else { "" };
        format!("{} {} for {from}: {}, {at}.{draw}{ammo}", if first { "swap in the" } else { "The" }, p.new, percent(p))
    };
    let mut say = format!("For the {name}{within}, {}", one(&picks[0], true));
    // The next: another kind, or a player's better one.
    for p in picks.iter().skip(1).take(2) {
        say.push(' ');
        say.push_str(&one(p, false));
    }
    if changed > 0 {
        say.push_str(&format!(" That counts the {} you've changed yourself.", if changed == 1 { "part".to_owned() } else { format!("{} parts", count_word(changed)) }));
    }
    let rows = picks
        .iter()
        .take(12)
        .map(|p| format!("{} > {}{}|+{:.0}%  {}{}", p.now, p.new, if p.count > 1 { format!(" x{}", p.count) } else { String::new() }, p.gain * 100.0, money(p.offer.price), if p.offer.player { " (player)" } else { "" }))
        .collect();
    (say, Some((format!("Upgrades: {name}"), if want.goal == "quiet" { "Quieter parts on sale".into() } else { "Better parts on sale".into() }, rows, "The game's files and UEX".into())))
}

/// The answer to a question about upgrades. `ship` is the one you're in or flew last.
pub fn answer(dir: &Path, want: &Want, ship: &str, here: &str) -> Result<(String, Option<Card>)> {
    let Some(gd) = crate::gamedata::current() else {
        return Ok(("I don't have the ships' figures yet. The game's files are still being read.".into(), None));
    };
    let kept = LAST.lock().expect("upgrade").as_ref().map(|(_, _, s)| s.clone()).unwrap_or_default();
    let found = named_ship(&gd.vehicles, &want.said, if ship.is_empty() { &kept } else { ship }).or_else(|| ship_called(&gd.vehicles, ship)).or_else(|| ship_called(&gd.vehicles, &kept));
    let Some((_, v)) = found else {
        return Ok(("Which ship? Get in it, or say its name with the question.".into(), None));
    };
    *LAST.lock().expect("upgrade") = Some((Instant::now(), want.clone(), v.name.clone()));
    let (slots, changed) = fitted_now(dir, &gd, v);
    if want.just_list {
        return Ok(listing(&v.name, &slots, &gd.parts, want));
    }
    let names: HashSet<String> = gd.parts.values().map(|p| p.name.to_lowercase()).collect();
    load(&names)?;
    let g = GOODS.lock().expect("goods");
    let empty = Goods::default();
    let p = picks(&slots, &gd.parts, g.as_ref().map_or(&empty, |x| &x.1), want, here);
    *SPOKEN.lock().expect("spoken") = p.first().map(|p| p.offer.price);
    Ok(tell(&v.name, &p, want, changed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn part(kind: &str, name: &str, size: u8, set: impl Fn(&mut PartStats)) -> PartStats {
        let mut p = PartStats { kind: kind.into(), name: name.into(), size, ..Default::default() };
        set(&mut p);
        p
    }

    #[test]
    fn questions() {
        let k = |s: &str| ask(s).map(|w| (w.kinds, w.goal, w.budget, w.just_list));
        assert_eq!(k("What upgrades would you suggest for my ship?"), Some((vec![], "", None, false)));
        assert_eq!(k("Look at my loadout and suggest something better"), Some((vec![], "", None, false)));
        assert_eq!(k("What's a better quantum drive for my Zeus?"), Some((vec!["QuantumDrive"], "", None, false)));
        assert_eq!(k("Can you recommend better shields under 200k?"), Some((vec!["Shield"], "", Some(200_000.0), false)));
        assert_eq!(k("upgrade my coolers for less than half a million"), Some((vec!["Cooler"], "", Some(500_000.0), false)));
        assert_eq!(k("what should I upgrade for under two hundred thousand"), Some((vec![], "", Some(200_000.0), false)));
        assert_eq!(k("What upgrades make my ship stealthier?"), Some((vec![], "quiet", None, false)));
        assert_eq!(k("What shields do I have fitted?"), Some((vec!["Shield"], "", None, true)));
        assert_eq!(k("What's in my loadout?"), Some((vec![], "", None, true)));
        for no in ["Upgrade the app", "Set power to shields", "What's my quantum fuel?", "raise shields", "what's the best route for gold", "is there better armor", "play something better", "What's my shield status", "best place to mine", "put more power to weapons"] {
            assert_eq!(k(no), None, "{no}");
        }
    }

    const LOG: &str = "<2026-12-17T00:19:23.543Z> [Notice] <Loadout Save Entries> The loadout save of entity 901408794518 in inventory 875521371809:Location:1123010922 has 4 attach entries and 4 detach entries from the editor: [Team_GameServices][Loadout][EntityGraph]
<2026-12-17T00:19:23.543Z>    Detach EntityId[901408794633], EntityClass[COOL_JUST_S02_CoolCore_SCItem], Parent[901408794518], Port[hardpoint_cooler_right_cl], PortCrc[3143010935], InLastSaveMap[yes]
<2026-12-17T00:19:23.543Z>    Attach EntityId[901408688325], EntityClass[COOL_IASI_S02_Name], Parent[901408794518], Port[hardpoint_cooler_right_cl], PortCrcSent[3143010935], PortCrcOfItem[3143010935]
<2026-12-17T00:19:23.756Z>    Attach EntityId[901408688325], Parent[901408794518], Port[hardpoint_cooler_right_cl], PortCrc[3143010935], ParentInResponse[yes], GraphOccupant[901408794633], GraphOccupantCount[1], DetachSource[editor]";

    #[test]
    fn changes_from_the_log() {
        let c = changes_in(LOG);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].on, [("hardpoint_cooler_right_cl".to_owned(), "cool_iasi_s02_name".to_owned())]);
        let parts: HashMap<String, PartStats> = [("cool_just_s02_coolcore_scitem".to_owned(), part("Cooler", "CoolCore", 2, |_| {})), ("cool_iasi_s02_name".to_owned(), part("Cooler", "New", 2, |_| {}))].into();
        let v = |port: &str| VehicleFiles { slots: vec![("hardpoint_cooler_left_cl".into(), "cool_just_s02_coolcore_scitem".into()), (port.into(), "cool_just_s02_coolcore_scitem".into())], ..Default::default() };
        let (now, n) = fitted(&v("hardpoint_cooler_right_cl"), &parts, &c);
        assert_eq!((n, now[0].1.as_str(), now[1].1.as_str()), (1, "cool_just_s02_coolcore_scitem", "cool_iasi_s02_name"));
        // Another ship, with no such slot: not its change.
        assert_eq!(fitted(&v("hardpoint_cooler_right"), &parts, &c).1, 0);
    }

    #[test]
    fn suggestions() {
        let parts: HashMap<String, PartStats> = [
            ("a".to_owned(), part("Shield", "Aspis", 2, |p| p.shield_hp = 1000.0)),
            ("b".to_owned(), part("Shield", "FullStop", 2, |p| { p.shield_hp = 1350.0; p.power_draw = 1.0 })),
            ("c".to_owned(), part("Shield", "FR-76", 2, |p| p.shield_hp = 1600.0)),
            ("d".to_owned(), part("Shield", "Nowhere", 2, |p| p.shield_hp = 9000.0)),
            ("e".to_owned(), part("Shield", "Big", 3, |p| p.shield_hp = 9000.0)),
        ]
        .into();
        let names: HashSet<String> = parts.values().map(|p| p.name.to_lowercase()).collect();
        let g = goods(
            &[json!({"id_item": 1, "id_terminal": 7, "item_name": "FullStop", "price_buy": 80000}), json!({"id_item": 1, "id_terminal": 8, "item_name": "FullStop", "price_buy": 70000}), json!({"id_item": 3, "id_terminal": 8, "item_name": "Big", "price_buy": 70000})],
            &[json!({"id": 7, "nickname": "Platinum HUR-L5", "star_system_name": "Stanton"}), json!({"id": 8, "nickname": "Orbituary", "star_system_name": "Pyro"})],
            &[json!({"id_item": 9, "title": "WTS FR-76 cheap", "operation": "sell", "currency": "UEC", "price": "1000000"}), json!({"id_item": 9, "title": "FR-76 Sniper Rifle", "operation": "sell", "currency": "UEC", "price": "2000"}), json!({"id_item": 9, "title": "FR-76", "operation": "buy", "currency": "UEC", "price": "5000"})],
            &names,
        );
        let slots: Vec<(String, String)> = vec![("1".into(), "a".into()), ("2".into(), "a".into())];
        let w = ask("what upgrades should I get").unwrap();
        let p = picks(&slots, &parts, &g, &w, "Stanton");
        assert_eq!(p.iter().map(|x| (x.new.as_str(), x.offer.price, x.count)).collect::<Vec<_>>(), [("FullStop", 80000.0, 2), ("FR-76", 1_000_000.0, 2)]);
        let say = tell("Zeus CL", &p, &w, 1).0;
        assert_eq!(say, "For the Zeus CL, swap in the FullStop for your two Aspis shields: 35 percent stronger, 80 thousand aUEC each at Platinum HUR-L5, Stanton. It draws 2 more power in all. The FR-76 for your two Aspis shields: 60 percent stronger, a player on the UEX marketplace wants 1 million aUEC each. That counts the part you've changed yourself.");
        // Within a budget, and nothing at all.
        let w = ask("better shields for my ship under 75k").unwrap();
        assert_eq!(picks(&slots, &parts, &g, &w, "Stanton")[0].offer.system, "Pyro");
        let w = ask("better shields for my ship under 5k").unwrap();
        assert!(tell("Zeus CL", &picks(&slots, &parts, &g, &w, ""), &w, 0).0.starts_with("I don't see any better shields for the Zeus CL on sale for under 5,000"));
    }

    /// Development: the real figures and prices (UP: a file with parts, vehicles, prices, market, terminals).
    #[test]
    #[ignore]
    fn the_real_thing() {
        let d: J = serde_json::from_slice(&std::fs::read(std::env::var("UP").expect("UP")).unwrap()).unwrap();
        let mut parts: HashMap<String, PartStats> = HashMap::new();
        for (c, p) in d["parts"].as_object().unwrap() {
            let mut q: PartStats = serde_json::from_value(p.clone()).unwrap();
            q.damage = p["dmg"].as_str().unwrap_or("").to_owned();
            q.reach = p["range"].as_f64().unwrap_or(0.0);
            parts.insert(c.clone(), q);
        }
        let ships: HashMap<String, VehicleFiles> = d["vehicles"].as_object().unwrap().iter().map(|(c, v)| (c.clone(), VehicleFiles { name: v["name"].as_str().unwrap_or("").into(), slots: serde_json::from_value(v["slots"].clone()).unwrap(), ..Default::default() })).collect();
        let names: HashSet<String> = parts.values().map(|p| p.name.to_lowercase()).collect();
        let l = |k: &str| d[k].as_array().unwrap().clone();
        let g = goods(&l("prices"), &l("terminals"), &l("market"), &names);
        for q in ["what upgrades should I get for my Zeus CL", "better shields for my Cutlass Black", "what's a faster quantum drive for my Freelancer", "upgrades for my Gladius for dogfighting", "better guns for my Hornet Mk II under 100k", "upgrades to make my Sabre stealthier", "upgrades for my Polaris", "what's in the loadout on my 890 Jump", "upgrades for my 890 Jump", "better quantum drive with more range for my Corsair", "upgrade the power plant in my Avenger Titan"] {
            let w = ask(q).unwrap_or_else(|| panic!("{q}"));
            let (c, v) = named_ship(&ships, &w.said, "Anvil F7C Hornet Mk II").unwrap_or_else(|| panic!("{q}"));
            let (say, card) = if w.just_list { listing(&v.name, &v.slots, &parts, &w) } else { tell(&v.name, &picks(&v.slots, &parts, &g, &w, "Stanton"), &w, 0) };
            println!("\n{q}  [{c}]\n  {say}");
            for r in card.map(|c| c.2).unwrap_or_default() { println!("     {r}"); }
        }
    }
}
