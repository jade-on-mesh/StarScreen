//! Three lists for the panels (sheets.rs has their format): your ship's parts and which are worth
//! changing, the blueprints you have and what they still take, and Wikelo's trades.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

use crate::fields_gen::id;
use crate::gamedata::{GameData, Recipe};
use crate::gather::{Seen, Where};
use crate::sheets::{plain, thousands};
use crate::upgrade::{cap, spoken_kind, Pick};
use crate::wire::Value;

/// What the lists need to know about now.
#[derive(Default)]
pub struct Now {
    /// The ship you're in, or were last in.
    pub ship: String,
    pub on_foot: bool,
    pub system: String,
    pub contract: String,
}

impl Now {
    pub fn from(snap: &crate::snapshot::Snapshot) -> Now {
        static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
        let t = |f: u16| match snap.get(f) { Value::Str(s) => s.clone(), _ => String::new() };
        let mut last = LAST.lock().expect("last ship");
        let ship = t(id::VEH_NAME);
        if !ship.is_empty() {
            last.clone_from(&ship);
        } else if last.is_empty() {
            // From before StarScreen was started: the one the trade page goes by.
            *last = t(id::TRD_HOLD_SHIP).split('|').next().unwrap_or("").to_owned();
        }
        let contract = if matches!(snap.get(id::HAS_CONTRACT), Value::Bool(true)) { t(id::CONTRACT_TITLE) } else { String::new() };
        Now { on_foot: ship.is_empty(), ship: last.clone(), system: crate::tradeplan::system_now(snap), contract }
    }
}

/// Rows with these numbers and up are ticks; and places to go. (Rows below open something.)
const TICK: i16 = 1_000;
const GO: i16 = 10_000;
/// Things in one recipe or trade; places listed for each.
const PER: i16 = 32;
const SPOTS: i16 = 3;
pub const NO_DATA: &str = "N\tThis comes from the game's own files, which StarScreen hasn't read yet. Start the game once with StarScreen running.\n";

pub fn back(to: &str) -> String {
    format!("I\t-1\t3\t{to}\t\n")
}

// ---- Loadout ----------------------------------------------------------------------------------------

pub fn loadout(dir: &Path, op: u8, arg: i16, at: &Now) -> String {
    let head = "T\tLoadout\n".to_owned();
    let Some(gd) = crate::gamedata::current() else { return head + NO_DATA };
    let v = crate::upgrade::ship_called(&gd.vehicles, &at.ship).or_else(|| crate::upgrade::named_ship(&gd.vehicles, &at.ship, &at.ship));
    let Some((_, v)) = v.filter(|_| !at.ship.is_empty()) else { return head + "N\tSit in a ship once, and its parts are listed here.\n" };
    let (slots, changed) = crate::upgrade::fitted_now(dir, &gd, v);
    let picks = crate::upgrade::picks_now(&slots, &gd, &at.system);
    let good = match &picks { Some(Ok(p)) => p.as_slice(), _ => &[] };
    let n = if arg >= TICK { arg - TICK } else { arg };
    if let Some(p) = usize::try_from(n).ok().and_then(|n| good.get(n)) {
        let buy = crate::shoplist::Buy { item: p.new.clone(), shop: String::new(), price: p.offer.price.max(0.0) as u64 };
        if op == 1 && arg >= TICK && !p.offer.player {
            crate::sheets::toggle(dir, buy, &p.offer.place, &p.offer.system);
        }
        return pick_lines(p, n, crate::sheets::listed(&crate::sheets::shopping(dir), &p.new));
    }
    loadout_lines(&v.name, &gd, &slots, changed, picks.as_ref().map(|r| r.as_ref().map(Vec::as_slice).map_err(String::as_str)))
}

fn loadout_lines(name: &str, gd: &GameData, slots: &[(String, String)], changed: usize, picks: Option<Result<&[Pick], &str>>) -> String {
    let mut o = format!("T\tLoadout\nH\t{}\t\n", plain(name));
    match picks {
        None => o += "W\tLooking up what's on sale...\n",
        Some(Err(_)) => o += "N\tThe shops' prices didn't come. Open this again in a moment.\n",
        Some(Ok([])) => o += "N\tNothing on sale beats what's fitted.\n",
        Some(Ok(p)) => {
            o += "H\tWorth buying\taUEC each\n";
            for (i, p) in p.iter().take(6).enumerate() {
                let _ = writeln!(o, "I\t{i}\t3\t{} S{}: {}, {}\t{}", cap(spoken_kind(&p.kind, 1)), p.size, plain(&p.new), short(p), thousands(p.offer.price.max(0.0) as u64));
            }
        }
    }
    let mut any = false;
    for k in ["Shield", "WeaponGun", "Missile", "QuantumDrive", "PowerPlant", "Cooler", "Radar"] {
        let mut n: BTreeMap<(u8, &str), usize> = BTreeMap::new();
        for p in slots.iter().filter_map(|(_, c)| gd.parts.get(c)).filter(|p| p.kind == k) {
            *n.entry((p.size, p.name.as_str())).or_default() += 1;
        }
        if n.is_empty() {
            continue;
        }
        any = true;
        let _ = writeln!(o, "H\t{}\t", cap(spoken_kind(k, 2)));
        for ((size, name), c) in n.iter().rev() {
            let _ = writeln!(o, "I\t-1\t0\t{}{}\tS{size}", if *c > 1 { format!("{c} x ") } else { String::new() }, plain(name));
        }
    }
    o += "H\tService record\t\nI\t900\t3\tHours, landings, fights\t\n";
    if !any {
        return o + "N\tThe game's files list no parts for it.\n";
    }
    if changed > 0 {
        let _ = writeln!(o, "N\tWith the {changed} you changed yourself, as the game's log has it. Prices: UEX.");
    } else {
        o += "N\tAs it comes from the factory: the game's log shows no changes of yours. Prices: UEX.\n";
    }
    o
}

/// "+35% stronger".
fn short(p: &Pick) -> String {
    if p.what == "quieter" { crate::upgrade::percent(p) } else { format!("+{:.0}% {}", p.gain * 100.0, p.what.trim_start_matches("more ")) }
}

fn pick_lines(p: &Pick, n: i16, listed: bool) -> String {
    let mut o = format!("T\t{}\n{}", plain(&p.new), back("The whole loadout"));
    let _ = writeln!(o, "H\t{} S{}\t{}", cap(spoken_kind(&p.kind, 1)), p.size, short(p));
    let _ = writeln!(o, "I\t-1\t0\tTakes the place of\t{}{}", if p.count > 1 { format!("{} x ", p.count) } else { String::new() }, plain(&p.now));
    let each = p.offer.price.max(0.0) as u64;
    let _ = writeln!(o, "I\t-1\t0\tPrice\t{} aUEC", thousands(each));
    if p.count > 1 {
        let _ = writeln!(o, "I\t-1\t0\tFor all {}\t{} aUEC", p.count, thousands(each * p.count as u64));
    }
    let draw = (p.draw * p.count as f64).round();
    if draw.abs() >= 1.0 {
        let _ = writeln!(o, "I\t-1\t0\tPower it draws\t{draw:+.0}");
    }
    if p.ammo {
        o += "I\t-1\t0\tBallistic\tit can run dry\n";
    }
    if p.offer.player {
        let _ = writeln!(o, "N\tSold by a player on the UEX marketplace{}.", if p.offer.place.is_empty() { String::new() } else { format!(", at {}", plain(&p.offer.place)) });
    } else {
        let _ = writeln!(o, "H\tWhere to buy\t{}", plain(&p.offer.system));
        let _ = writeln!(o, "I\t-1\t0\t{}\t", plain(&p.offer.place));
        let _ = writeln!(o, "I\t{}\t{}\tOn the shopping list\t", TICK + n, if listed { 1 } else { 2 });
    }
    o
}

// ---- Things to gather: shared by blueprints and Wikelo ------------------------------------------------

/// One thing a recipe or a trade takes.
pub struct Need {
    pub item: String,
    /// "Frame", for a recipe's slot.
    pub slot: String,
    /// Pieces, or SCU.
    pub n: f32,
    pub scu: bool,
    pub quality: u32,
}

/// How much of it you have, and whether you said so yourself.
fn have(key: &str, w: &Need, seen: &Seen) -> (f32, bool) {
    match crate::wikelo::said(key, &w.item) {
        // (A tick is worth the lot; the app's numbers are pieces.)
        Some(x) => (if w.scu { w.n } else { x as f32 }, true),
        None => (if w.scu { seen.scu(&w.item) } else { seen.pieces(&w.item) as f32 }, false),
    }
}
fn met(key: &str, w: &Need, seen: &Seen) -> bool {
    have(key, w, seen).0 + 1e-4 >= w.n
}
pub fn amount(n: f32, scu: bool) -> String {
    if scu { format!("{} SCU", format!("{n:.3}").trim_end_matches('0').trim_end_matches('.')) } else { thousands(n.max(0.0) as u64) }
}

/// What a list's key ("make:LifeGuard Refill", or a Wikelo trade's) takes.
pub fn needs_of(gd: &GameData, key: &str) -> Vec<Need> {
    match key.strip_prefix("make:") {
        Some(n) => gd.recipes.iter().find(|r| r.name == n).map(recipe_needs).unwrap_or_default(),
        None => gd.wikelo.iter().find(|t| t.key == key).map(trade_needs).unwrap_or_default(),
    }
}

/// The row that puts it on the gathering list, or takes it off (the last number a recipe has).
fn on_list(dir: &Path, key: &str, at: usize) -> String {
    format!("I\t{}\t{}\tOn the gathering list\t\n", TICK + at as i16 * PER + PER - 1, if crate::gathering::listed(dir, key) { 1 } else { 2 })
}
fn swap_list(dir: &Path, key: &str) {
    crate::gathering::set(dir, key, u32::from(!crate::gathering::listed(dir, key)));
}

/// A tick on row `k`: you have it, or you don't after all.
fn tick(key: &str, w: &Need, seen: &Seen) {
    let on = met(key, w, seen);
    crate::wikelo::set(key, &w.item, if on { 0 } else { w.n.ceil().max(1.0) as u32 });
}

fn need_lines(key: &str, needs: &[Need], at: i16, seen: &Seen, find: &dyn Fn(&str) -> Where) -> String {
    let mut o = String::new();
    for (k, w) in needs.iter().enumerate().take(PER as usize - 1) {
        let (h, said) = have(key, w, seen);
        let ok = h + 1e-4 >= w.n;
        let slot = if w.slot.is_empty() { String::new() } else { format!(" ({})", plain(&w.slot)) };
        let q = if w.quality > 0 { format!(", quality {}+", w.quality) } else { String::new() };
        let right = if ok && said { "you have it".to_owned() } else if h > 0.0 { format!("seen {}", amount(h, w.scu)) } else { String::new() };
        let _ = writeln!(o, "I\t{}\t{}\t{} {}{slot}{q}\t{right}", TICK + at * PER + k as i16, if ok { 1 } else { 2 }, amount(w.n, w.scu), plain(&w.item));
    }
    // Where the rest is.
    let mut some = false;
    for (k, w) in needs.iter().enumerate().take(PER as usize - 1).filter(|(_, w)| !met(key, w, seen)) {
        let f = find(&w.item);
        if f.spots.is_empty() && f.loot.is_empty() {
            continue;
        }
        some |= !f.spots.is_empty();
        let _ = writeln!(o, "H\t{}\t{}", plain(&w.item), if f.spots.is_empty() { "Loot" } else { f.how });
        for (place, rare) in &f.loot {
            let _ = writeln!(o, "I\t-1\t0\t{}\t{}", plain(place), plain(rare));
        }
        for (j, s) in f.spots.iter().take(SPOTS as usize).enumerate() {
            let right = s.dist.clone().unwrap_or_else(|| format!("{:.0}%", s.share));
            let _ = writeln!(o, "I\t{}\t3\t{}, {}\t{right}", go_row(at, k, j), plain(&s.body), plain(&s.system));
        }
    }
    o + if some { "N\tTouch a place to set a course. What you store, buy and carry ticks itself off; touch the rest as you get it.\n" } else { "N\tWhat you store, buy and carry ticks itself off; touch the rest as you get it. What isn't placed here is bought or looted.\n" }
}

fn go_row(at: i16, k: usize, j: usize) -> i32 {
    i32::from(GO) + i32::from(at) * i32::from(PER) * i32::from(SPOTS) + k as i32 * i32::from(SPOTS) + j as i32
}

/// What a row's number stands for: the recipe or trade, and the thing in it (and the place).
#[derive(Debug, PartialEq)]
enum Row {
    Top,
    Open(usize),
    Tick(usize, usize),
    Go(usize, usize, usize),
}
fn row(arg: i16) -> Row {
    let (per, spots) = (PER as usize, SPOTS as usize);
    match arg {
        i16::MIN..=-1 => Row::Top,
        a if a >= GO => {
            let a = (a - GO) as usize;
            Row::Go(a / (per * spots), a % (per * spots) / spots, a % spots)
        }
        a if a >= TICK => Row::Tick((a - TICK) as usize / per, (a - TICK) as usize % per),
        a => Row::Open(a as usize),
    }
}

/// A course to the place touched; its name.
fn go(gd: &GameData, item: &str, j: usize) -> Option<String> {
    let s = crate::gather::where_to(gd, item).spots.into_iter().nth(j)?;
    crate::navigator::APP_CMDS.lock().expect("nav cmds").push(crate::navigator::Cmd::Set(crate::navigator::Target::parse(&s.key)?));
    Some(s.body)
}

// ---- Blueprints --------------------------------------------------------------------------------------

/// Rows there's room to number (GO + 200 * 96 is under 32,767).
const MOST: usize = 200;

/// The recipes listed: yours by name, then the ones the contract you track may give you.
fn listed<'a>(gd: &'a GameData, owned: &[String], contract: &str) -> (Vec<&'a Recipe>, usize) {
    let is = |r: &Recipe| owned.iter().any(|o| o.eq_ignore_ascii_case(&r.name));
    let mut v: Vec<&Recipe> = gd.recipes.iter().filter(|r| is(r)).collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v.dedup_by(|a, b| a.name == b.name);
    v.truncate(MOST);
    let mine = v.len();
    if let Some((_, _, _, names)) = gd.contract_blueprints(contract, &|n| owned.iter().any(|o| o.eq_ignore_ascii_case(n))).filter(|_| !contract.is_empty()) {
        for n in names {
            if let Some(r) = gd.recipes.iter().find(|r| r.name.eq_ignore_ascii_case(&n)) {
                v.push(r);
            }
        }
    }
    v.truncate(MOST);
    (v, mine)
}

fn recipe_needs(r: &Recipe) -> Vec<Need> {
    r.slots.iter().filter(|s| !s.material.is_empty()).map(|s| Need { item: s.material.clone(), slot: s.slot.clone(), n: if s.count > 0 { s.count as f32 } else { s.scu }, scu: s.count == 0, quality: s.min_quality }).collect()
}
pub fn recipe_key(r: &Recipe) -> String {
    format!("make:{}", r.name)
}

pub fn craft(dir: &Path, op: u8, arg: i16, now: &Now) -> String {
    let Some(gd) = crate::gamedata::current() else { return format!("T\tCrafting\n{NO_DATA}") };
    let owned = crate::logbook::owned_names(dir);
    let (list, mine) = listed(&gd, &owned, &now.contract);
    let seen = crate::gather::seen();
    let find = |i: &str| crate::gather::where_to(&gd, i);
    let mut said = String::new();
    let at = match row(arg) {
        Row::Top => return craft_lines(&list, mine, gd.recipes.len(), &seen),
        Row::Open(a) => a,
        Row::Tick(a, k) if k == PER as usize - 1 => {
            if let Some(r) = list.get(a).filter(|_| op == 1) {
                swap_list(dir, &recipe_key(r));
            }
            a
        }
        Row::Tick(a, k) => {
            if let Some((r, w)) = list.get(a).filter(|_| op == 1).and_then(|r| recipe_needs(r).into_iter().nth(k).map(|w| (r, w))) {
                tick(&recipe_key(r), &w, &seen);
            }
            a
        }
        Row::Go(a, k, j) => {
            if let Some(b) = list.get(a).and_then(|r| recipe_needs(r).into_iter().nth(k)).and_then(|w| go(&gd, &w.item, j)) {
                said = format!("N\tCourse set for {}.\n", plain(&b));
            }
            a
        }
    };
    let Some(r) = list.get(at) else { return craft_lines(&list, mine, gd.recipes.len(), &seen) };
    recipe_lines(r, at, at < mine, &seen, &find, &(said + &on_list(dir, &recipe_key(r), at)))
}

fn craft_lines(list: &[&Recipe], mine: usize, all: usize, seen: &Seen) -> String {
    let mut o = "T\tCrafting\n".to_owned();
    let mut part = |head: &str, from: usize, v: &[&Recipe]| {
        if v.is_empty() {
            return;
        }
        let _ = writeln!(o, "H\t{head}\t{}", v.len());
        for (i, r) in v.iter().enumerate() {
            let w = recipe_needs(r);
            let n = w.iter().filter(|w| met(&recipe_key(r), w, seen)).count();
            let _ = writeln!(o, "I\t{}\t3\t{}\t{}", from + i, plain(&r.name), if n == w.len() { "ready to make".to_owned() } else { format!("{n} of {}", w.len()) });
        }
    };
    part("Your blueprints", 0, &list[..mine]);
    part("From the contract you track", mine, &list[mine..]);
    if mine == 0 {
        o += "N\tNo blueprints yet. The ones you get are noted here as the game's log shows them.\n";
    }
    let _ = writeln!(o, "N\tLook up any of the {} there are in the app, under Resources.", thousands(all as u64));
    o
}

fn recipe_lines(r: &Recipe, at: usize, mine: bool, seen: &Seen, find: &dyn Fn(&str) -> Where, said: &str) -> String {
    let time = if r.minutes < 1.0 { format!("{:.0} s", r.minutes * 60.0) } else if r.minutes < 60.0 { format!("{:.0} min", r.minutes) } else { format!("{:.1} h", r.minutes / 60.0) };
    format!("T\t{}\n{}{said}H\tIt takes\t{time}\n{}{}", plain(&r.name), back("All blueprints"), if mine { "" } else { "N\tNot yours yet.\n" }, need_lines(&recipe_key(r), &recipe_needs(r), at as i16, seen, find))
}

// ---- Wikelo --------------------------------------------------------------------------------------------

use crate::gamedata::WikeloTrade;

fn trade_needs(t: &WikeloTrade) -> Vec<Need> {
    t.wants.iter().map(|(i, n)| Need { item: i.clone(), slot: String::new(), n: *n as f32, scu: false, quality: 0 }).collect()
}

pub fn wikelo(dir: &Path, op: u8, arg: i16, now: &Now) -> String {
    let Some(gd) = crate::gamedata::current() else { return format!("T\tWikelo's trades\n{NO_DATA}") };
    let seen = crate::gather::seen();
    let mut said = String::new();
    let at = match row(arg) {
        Row::Top => return wikelo_lines(&gd.wikelo, &seen, &now.contract),
        Row::Open(a) => a,
        Row::Tick(a, k) if k == PER as usize - 1 => {
            if let Some(t) = gd.wikelo.get(a).filter(|_| op == 1) {
                swap_list(dir, &t.key);
            }
            a
        }
        Row::Tick(a, k) => {
            if let Some((t, w)) = gd.wikelo.get(a).filter(|_| op == 1).and_then(|t| trade_needs(t).into_iter().nth(k).map(|w| (t, w))) {
                tick(&t.key, &w, &seen);
            }
            a
        }
        Row::Go(a, k, j) => {
            if let Some(b) = gd.wikelo.get(a).and_then(|t| trade_needs(t).into_iter().nth(k)).and_then(|w| go(&gd, &w.item, j)) {
                said = format!("N\tCourse set for {}.\n", plain(&b));
            }
            a
        }
    };
    let Some(t) = gd.wikelo.get(at) else { return wikelo_lines(&gd.wikelo, &seen, &now.contract) };
    trade_lines(t, at, &seen, &|i| crate::gather::where_to(&gd, i), &(said + &on_list(dir, &t.key, at)))
}

/// The one you track first, then those you have something for, nearest done first, then the rest.
fn wikelo_lines(all: &[WikeloTrade], seen: &Seen, contract: &str) -> String {
    let mut o = "T\tWikelo's trades\n".to_owned();
    if all.is_empty() {
        return o + NO_DATA;
    }
    let mut v: Vec<(usize, &WikeloTrade, usize, usize)> = all.iter().enumerate().map(|(i, t)| {
        let w = trade_needs(t);
        (i, t, w.iter().filter(|w| met(&t.key, w, seen)).count(), w.len())
    }).collect();
    v.sort_by(|a, b| (b.2 * a.3).cmp(&(a.2 * b.3)).then(a.1.title.cmp(&b.1.title)));
    let tracked = |t: &WikeloTrade| !contract.is_empty() && t.title.eq_ignore_ascii_case(contract.trim());
    let mut part = |head: &str, f: &dyn Fn(&(usize, &WikeloTrade, usize, usize)) -> bool| {
        let v: Vec<_> = v.iter().filter(|x| f(x)).collect();
        if v.is_empty() {
            return;
        }
        let _ = writeln!(o, "H\t{head}\t{}", if head == "Tracked now" { String::new() } else { v.len().to_string() });
        for (i, t, n, of) in v {
            let _ = writeln!(o, "I\t{i}\t3\t{}\t{}", plain(&t.title), if n == of { "ready to trade".to_owned() } else { format!("{n} of {of}") });
        }
    };
    part("Tracked now", &|x| tracked(x.1));
    part("Started", &|x| !tracked(x.1) && x.2 > 0);
    let mut groups: Vec<&str> = all.iter().map(|t| t.group.as_str()).collect();
    groups.sort_by_key(|g| (*g == "Vehicles", *g));
    groups.dedup();
    for g in groups {
        let name = if g == "Standard" { "Favors" } else { g };
        part(&plain(name), &|x| !tracked(x.1) && x.2 == 0 && x.1.group == g);
    }
    o + "N\tFrom the game's own files. What you store, buy and carry counts by itself.\n"
}

fn trade_lines(t: &WikeloTrade, at: usize, seen: &Seen, find: &dyn Fn(&str) -> Where, said: &str) -> String {
    let mut o = format!("T\t{}\n{}{said}H\tYou get\t{}\n", plain(&t.title), back("All of his trades"), if t.gives.len() > 1 { t.gives.len().to_string() } else { String::new() });
    for g in t.gives.iter().take(8) {
        let _ = writeln!(o, "I\t-1\t0\t{}\t", plain(g));
    }
    if t.gives.len() > 8 {
        let _ = writeln!(o, "N\tAnd {} more.", t.gives.len() - 8);
    }
    o + "H\tHe wants\t\n" + &need_lines(&t.key, &trade_needs(t), at as i16, seen, find)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gamedata::{PartStats, Slot};
    use crate::gather::Spot;
    use crate::upgrade::Offer;

    fn nowhere(_: &str) -> Where {
        Where { how: "Buy or loot", spots: vec![], loot: vec![] }
    }

    #[test]
    fn rows_find_their_way_back() {
        assert_eq!((row(-1), row(7), row(TICK + 3 * PER + 5)), (Row::Top, Row::Open(7), Row::Tick(3, 5)));
        assert_eq!(row(go_row(36, 14, 2) as i16), Row::Go(36, 14, 2));
        assert!(go_row(MOST as i16 - 1, PER as usize - 1, 2) <= i32::from(i16::MAX));
        assert!(TICK as usize + MOST * PER as usize <= GO as usize);
    }

    #[test]
    fn a_trade_and_a_recipe() {
        let t = WikeloTrade { key: "test:t".into(), title: "Fun Skull Gun".into(), group: "Small Items".into(), wants: vec![("Tundra Kopion Horn".into(), 20), ("Jaclium (Ore)".into(), 5)], gives: vec!["Parallax".into()] };
        let l = trade_lines(&t, 2, &Seen::default(), &|i| if i.starts_with("Jac") { Where { how: "Mine (by hand)", spots: vec![Spot { body: "Daymar".into(), system: "Stanton".into(), key: "body:1".into(), share: 12.0, dist_m: None, dist: None }], loot: vec![] } } else { nowhere(i) }, "");
        assert!(l.starts_with("T\tFun Skull Gun\nI\t-1\t3\tAll of his trades\t\nH\tYou get\t\nI\t-1\t0\tParallax\t\nH\tHe wants\t\nI\t1064\t2\t20 Tundra Kopion Horn\t\nI\t1065\t2\t5 Jaclium (Ore)\t\nH\tJaclium (Ore)\tMine (by hand)\nI\t10195\t3\tDaymar, Stanton\t12%\n"), "{l}");
        let w = wikelo_lines(std::slice::from_ref(&t), &Seen::default(), "fun skull gun");
        assert!(w.contains("H\tTracked now\t\nI\t0\t3\tFun Skull Gun\t0 of 2\n"), "{w}");
        let r = Recipe { name: "LifeGuard Refill".into(), minutes: 1.0 / 6.0, slots: vec![Slot { slot: "Case".into(), material: "Recycled Material Composite".into(), scu: 0.01, ..Default::default() }, Slot { slot: "Amino Solution".into(), material: "Degnous Root".into(), count: 1, ..Default::default() }] };
        let l = recipe_lines(&r, 0, true, &Seen::default(), &nowhere, "");
        assert!(l.contains("H\tIt takes\t10 s\nI\t1000\t2\t0.01 SCU Recycled Material Composite (Case)\t\nI\t1001\t2\t1 Degnous Root (Amino Solution)\t\n"), "{l}");
        assert!(craft_lines(&[&r], 1, 1706, &Seen::default()).contains("I\t0\t3\tLifeGuard Refill\t0 of 2\n"));
    }

    #[test]
    fn a_loadout() {
        let p = |kind: &str, name: &str, size| PartStats { kind: kind.into(), name: name.into(), size, ..Default::default() };
        let gd = GameData { parts: [("a".to_owned(), p("Shield", "Aspis", 2)), ("r".to_owned(), p("Radar", "Eye", 1))].into(), ..Default::default() };
        let slots = vec![("1".to_owned(), "a".to_owned()), ("2".into(), "a".into()), ("3".into(), "r".into())];
        let pick = Pick { kind: "Shield".into(), size: 2, count: 2, now: "Aspis".into(), new: "FullStop".into(), gain: 0.35, what: "stronger", offer: Offer { price: 80_000.0, place: "Platinum HUR-L5".into(), system: "Stanton".into(), player: false }, draw: 1.0, ammo: false };
        let l = loadout_lines("Zeus", &gd, &slots, 1, Some(Ok(std::slice::from_ref(&pick))));
        assert!(l.starts_with("T\tLoadout\nH\tZeus\t\nH\tWorth buying\taUEC each\nI\t0\t3\tShield S2: FullStop, +35% stronger\t80,000\nH\tShields\t\nI\t-1\t0\t2 x Aspis\tS2\nH\tRadar\t\nI\t-1\t0\tEye\tS1\n"), "{l}");
        assert!(loadout_lines("Zeus", &gd, &slots, 0, None).contains("\nW\t"));
        let l = pick_lines(&pick, 0, true);
        assert!(l.contains("For all 2\t160,000 aUEC") && l.contains("draws\t+2") && l.ends_with("I\t1000\t1\tOn the shopping list\t\n"), "{l}");
    }

    /// All three from the real files: GD=gamedata.json, and SHIP. Prints them.
    #[test]
    #[ignore]
    fn from_real_files() {
        let gd: GameData = serde_json::from_slice(&std::fs::read(std::env::var("GD").unwrap()).unwrap()).unwrap();
        *crate::gamedata::GAME.lock().unwrap() = Some(std::sync::Arc::new(gd));
        let now = Now { ship: std::env::var("SHIP").unwrap_or_default(), system: "Stanton".into(), ..Default::default() };
        let dir = std::path::PathBuf::from(std::env::var("DIR").unwrap());
        let mut n = 0;
        let mut out = |t: String| {
            println!("==== {} bytes\n{t}", t.len());
            if let Ok(d) = std::env::var("OUT") {
                let list = [6, 6, 7, 7, 8, 8][n];
                let tex = crate::roommap::words_for_panel(14, format!("S\t{list}\t-1\n{t}"));
                std::fs::write(format!("{d}/list{n}.bin"), crate::planet::payloads(&tex).iter().flat_map(|p| p[10..].to_vec()).collect::<Vec<u8>>()).unwrap();
            }
            n += 1;
        };
        out(loadout(&dir, 0, -1, &now));
        out(loadout(&dir, 0, 0, &now));
        out(craft(&dir, 0, -1, &now));
        out(craft(&dir, 0, 0, &now));
        out(wikelo(&dir, 0, -1, &now));
        out(wikelo(&dir, 0, 2, &now));
    }
}
