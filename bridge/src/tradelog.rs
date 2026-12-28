//! Your own commodity trades, from the game's log: what you bought and sold, how much of it, for how
//! much, and what you made. The prices you really paid or got replace UEX's where yours are newer, so
//! the Trade page and the routes count with them. Kept on this PC (`trades.json`).
//!
//! The log's lines (5.0): a buy names the total price and the amount in cSCU, with its boxes; a sale
//! names the total too, but counts boxes, not SCU, so the SCU is worked out from the price where a
//! box size fits it.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};

use crate::gamelog::LogEvent;

/// Your own prices count this long.
const FRESH_MS: i64 = 30 * 86_400_000;
const KEEP: usize = 2000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Deal {
    pub ms: i64,
    pub sell: bool,
    /// The commodity's id, as the log writes it, and its name in the game.
    pub id: String,
    pub name: String,
    /// The shop, as the log writes it.
    pub shop: String,
    /// UEX's terminal (0: not known) and the place's name.
    #[serde(default)]
    pub term: i64,
    #[serde(default)]
    pub place: String,
    /// SCU (0: not known), and whether it's worked out from the price.
    pub scu: f64,
    #[serde(default)]
    pub guessed: bool,
    /// aUEC, for all of it.
    pub total: f64,
    /// Boxes: size and how many.
    #[serde(default)]
    pub boxes: Vec<(u32, u32)>,
    #[serde(default)]
    pub auto: bool,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Book {
    /// Older logs already read.
    #[serde(default)]
    read: BTreeSet<String>,
    pub deals: Vec<Deal>,
}

static BOOK: Mutex<Option<(PathBuf, Book)>> = Mutex::new(None);

fn file_in(dir: &Path) -> PathBuf {
    dir.join("trades.json")
}

fn with<R>(dir: &Path, f: impl FnOnce(&mut Book) -> R) -> R {
    let mut g = BOOK.lock().expect("trades");
    if g.as_ref().is_none_or(|(d, _)| d != dir) {
        let b = std::fs::read(file_in(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        *g = Some((dir.to_path_buf(), b));
    }
    f(&mut g.as_mut().expect("trades").1)
}

fn save(dir: &Path, b: &Book) {
    if let Ok(j) = serde_json::to_vec(b) {
        if let Err(e) = std::fs::write(file_in(dir), j) {
            tracing::warn!("trades.json: {e}");
        }
    }
}

pub fn deals(dir: &Path) -> Vec<Deal> {
    with(dir, |b| b.deals.clone())
}

fn bracket<'a>(l: &'a str, key: &str) -> Option<&'a str> {
    let i = l.find(&format!("{key}["))? + key.len() + 1;
    l[i..].split(']').next()
}

/// A line about a commodity trade: one you asked for, or the game turning one down.
pub fn parse(line: &str, utc_ms: i64) -> Option<LogEvent> {
    if line.contains("Commodity Transaction Response Error") {
        return Some(LogEvent::CommodityRefused { utc_ms, sell: bracket(line, "type").is_some_and(|t| t.to_lowercase().starts_with("sell")) });
    }
    let sell = line.contains("SShopCommoditySellRequest");
    if !sell && !line.contains("SShopCommodityBuyRequest") {
        return None;
    }
    let total: f64 = bracket(line, if sell { "amount" } else { "price" })?.parse().ok()?;
    let q = bracket(line, "quantity")?;
    let n: f64 = q.split_whitespace().next()?.parse().ok()?;
    let mut boxes = Vec::new();
    for part in line.split("boxSize[").skip(1) {
        let size = part.split(']').next().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0) as u32;
        let count = bracket(part, "unitAmount").and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0) as u32;
        if size > 0 && count > 0 {
            boxes.push((size, count));
        }
    }
    let (scu, pieces) = if q.contains("cSCU") {
        (n / 100.0, 0)
    } else if q.contains("SCU") {
        (n, 0)
    } else if boxes.is_empty() {
        (0.0, n as u32)
    } else {
        (boxes.iter().map(|(s, c)| f64::from(s * c)).sum(), n as u32)
    };
    Some(LogEvent::Commodity {
        utc_ms,
        pieces,
        deal: Box::new(Deal {
            ms: utc_ms,
            sell,
            id: bracket(line, "resourceGUID")?.to_lowercase(),
            shop: bracket(line, "shopName").unwrap_or("").to_owned(),
            scu,
            total,
            boxes,
            auto: line.contains("autoLoading[1]"),
            ..Default::default()
        }),
    })
}

/// How much `pieces` boxes sold for `total` were, at a price of `per` a SCU: exact for one box when a
/// box size fits, else the nearest whole SCU. None when no boxes could cost that (it's an item, not cargo).
fn scu_from_price(total: f64, pieces: u32, per: f64) -> Option<f64> {
    if per <= 0.0 || pieces == 0 || total <= 0.0 {
        return None;
    }
    let scu = total / per;
    if pieces == 1 {
        return [1.0, 2.0, 4.0, 8.0, 16.0, 24.0, 32.0].into_iter().find(|s| (scu / s - 1.0f64).abs() < 0.2);
    }
    let each = scu / f64::from(pieces);
    (0.8..=38.0).contains(&each).then(|| scu.round().max(1.0))
}

/// Names a trade and works out what the log leaves out. `price`: UEX's for this commodity here.
fn settle(d: &mut Deal, pieces: u32, price: impl Fn(&str) -> Option<f64>) {
    if d.name.is_empty() {
        d.name = crate::gamedata::current().and_then(|g| g.commodities.get(&crate::gamedata::contract_key(&d.id)).cloned()).unwrap_or_default();
    }
    if d.scu <= 0.0 {
        if let Some(s) = price(&d.name).and_then(|p| scu_from_price(d.total, pieces, p)) {
            (d.scu, d.guessed) = (s, true);
        }
    }
}

/// What a sale made: over what the same goods cost you, oldest bought first. None: you didn't buy
/// them (mined, salvaged, found, or bought before StarScreen could see).
pub fn profits(deals: &[Deal]) -> Vec<Option<f64>> {
    let mut held: HashMap<&str, VecDeque<(f64, f64)>> = HashMap::new();
    deals
        .iter()
        .map(|d| {
            let q = held.entry(d.id.as_str()).or_default();
            if !d.sell {
                if d.scu > 0.0 {
                    q.push_back((d.scu, d.total / d.scu));
                }
                return None;
            }
            let (mut left, mut cost) = (d.scu, 0.0);
            while left > 0.001 {
                let Some(f) = q.front_mut() else { break };
                let n = f.0.min(left);
                cost += n * f.1;
                left -= n;
                f.0 -= n;
                if f.0 <= 0.001 {
                    q.pop_front();
                }
            }
            let bought = d.scu - left;
            (bought > 0.001).then(|| d.total * bought / d.scu - cost)
        })
        .collect()
}

fn aeuc(n: f64) -> String {
    crate::logbook::group(n.round() as i64)
}

fn amount(d: &Deal) -> String {
    if d.scu > 0.0 { format!("{} SCU of ", crate::logbook::group(d.scu.round() as i64)) } else { String::new() }
}

/// One from earlier in this session's log, if it isn't kept yet. Where it was isn't known.
pub fn missed(dir: &Path, e: &LogEvent) {
    match e {
        LogEvent::Commodity { deal, pieces, .. } => {
            let mut d = (**deal).clone();
            settle(&mut d, *pieces, |_| None);
            with(dir, |b| {
                if !b.deals.iter().any(|x| x.ms == d.ms && x.id == d.id) {
                    b.deals.push(d);
                    b.deals.sort_by_key(|d| d.ms);
                    save(dir, b);
                }
            });
        }
        LogEvent::CommodityRefused { utc_ms, sell } => with(dir, |b| {
            if let Some(i) = b.deals.iter().rposition(|d| d.sell == *sell && (0..60_000).contains(&(utc_ms - d.ms))) {
                b.deals.remove(i);
                save(dir, b);
            }
        }),
        _ => {}
    }
}

/// Takes a trade in as it happens: the line for the log.
pub fn note(dir: &Path, deal: &Deal, pieces: u32) -> Option<String> {
    let mut d = deal.clone();
    if with(dir, |b| b.deals.iter().any(|x| x.ms == d.ms && x.id == d.id)) {
        return None;
    }
    let here = crate::trade::here();
    if let Some((term, place)) = &here {
        (d.term, d.place) = (*term, place.clone());
    }
    let term = d.term;
    settle(&mut d, pieces, |n| crate::trade::price_here(term, n, true));
    let line = with(dir, |b| {
        b.deals.push(d.clone());
        if b.deals.len() > KEEP {
            let n = b.deals.len() - KEEP;
            b.deals.drain(..n);
        }
        save(dir, b);
        let name = if d.name.is_empty() { "cargo".to_owned() } else { d.name.clone() };
        let at = if d.place.is_empty() { String::new() } else { format!(" at {}", d.place) };
        let made = if d.sell { profits(&b.deals).pop().flatten() } else { None };
        let made = made.map_or(String::new(), |m| format!(": {}{} profit", if m < 0.0 { "" } else { "+" }, aeuc(m)));
        format!("{} {}{name} for {} aUEC{at}{made}", if d.sell { "Sold" } else { "Bought" }, amount(&d), aeuc(d.total))
    });
    crate::trade::reprice(dir);
    crate::tradeplan::dealt(dir, &d);
    crate::hold::sold(dir, &d);
    Some(line)
}

/// The game turned a trade down just after you asked for it: it didn't happen.
pub fn refused(dir: &Path, utc_ms: i64, sell: bool) -> Option<String> {
    let gone = with(dir, |b| {
        let i = b.deals.iter().rposition(|d| d.sell == sell && (0..60_000).contains(&(utc_ms - d.ms)))?;
        let d = b.deals.remove(i);
        save(dir, b);
        Some(d)
    })?;
    crate::trade::reprice(dir);
    crate::tradeplan::undealt(dir, &gone);
    if sell {
        crate::hold::unsold(dir, &gone);
    }
    Some(format!("The terminal turned down the {} of {}", if sell { "sale" } else { "purchase" }, if gone.name.is_empty() { "cargo" } else { &gone.name }))
}

/// Trades in the game's older logs, each log read once. Where they were isn't known.
pub fn read_history(dir: &Path, channel_dirs: &[PathBuf]) -> usize {
    let mut found = 0;
    let files: Vec<PathBuf> = channel_dirs.iter().filter_map(|d| std::fs::read_dir(d.join("logbackups")).ok()).flatten().flatten().map(|e| e.path()).collect();
    for p in files {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !name.starts_with("Game") || !name.ends_with(".log") || with(dir, |b| b.read.contains(&name)) {
            continue;
        }
        let Ok(raw) = std::fs::read(&p) else { continue };
        let mut new: Vec<Deal> = Vec::new();
        for l in String::from_utf8_lossy(&raw).lines().filter(|l| l.contains("ommodity")) {
            match crate::gamelog::parse_line(l) {
                Some(LogEvent::Commodity { mut deal, pieces, .. }) => {
                    settle(&mut deal, pieces, |_| None);
                    new.push(*deal);
                }
                Some(LogEvent::CommodityRefused { utc_ms, sell }) => {
                    if new.last().is_some_and(|d| d.sell == sell && utc_ms - d.ms < 60_000) {
                        new.pop();
                    }
                }
                _ => {}
            }
        }
        with(dir, |b| {
            for d in new {
                if !b.deals.iter().any(|x| x.ms == d.ms && x.id == d.id) {
                    b.deals.push(d);
                    found += 1;
                }
            }
            b.deals.sort_by_key(|d| d.ms);
            b.read.insert(name);
        });
    }
    with(dir, |b| save(dir, b));
    found
}

/// The newest price you paid or got for each commodity at each terminal, a SCU: (terminal, name,
/// selling, price, when in seconds, SCU traded since `ms`).
pub fn my_prices(dir: &Path, now_ms: i64) -> Vec<Deal> {
    with(dir, |b| b.deals.iter().filter(|d| d.term > 0 && d.scu > 0.0 && !d.name.is_empty() && now_ms - d.ms < FRESH_MS).cloned().collect())
}

/// Sums since `from`: (spent, earned, profit on what you'd bought, SCU sold, trades).
fn sums(deals: &[Deal], made: &[Option<f64>], from: i64) -> (f64, f64, f64, f64, usize) {
    let mut s = (0.0, 0.0, 0.0, 0.0, 0);
    for (d, m) in deals.iter().zip(made).filter(|(d, _)| d.ms >= from) {
        if d.sell {
            s.1 += d.total;
            s.2 += m.unwrap_or(0.0);
            s.3 += d.scu;
        } else {
            s.0 += d.total;
        }
        s.4 += 1;
    }
    s
}

/// Midnight today, the pilot's own.
fn today_ms() -> i64 {
    use chrono::TimeZone;
    let d = chrono::Local::now().date_naive().and_hms_opt(0, 0, 0).unwrap_or_default();
    chrono::Local.from_local_datetime(&d).earliest().map_or(0, |t| t.timestamp_millis())
}

/// Trades read before the game's data had loaded get their names now.
fn name_late(dir: &Path) {
    let Some(g) = crate::gamedata::current() else { return };
    with(dir, |b| {
        let mut any = false;
        for d in b.deals.iter_mut().filter(|d| d.name.is_empty()) {
            if let Some(n) = g.commodities.get(&crate::gamedata::contract_key(&d.id)) {
                d.name.clone_from(n);
                any = true;
            }
        }
        if any {
            save(dir, b);
        }
    });
}

/// For the app: the trades, newest first, with what each made, and the sums.
pub fn report(dir: &Path) -> J {
    name_late(dir);
    let deals = deals(dir);
    let made = profits(&deals);
    let sum = |from: i64| {
        let s = sums(&deals, &made, from);
        json!({"spent": s.0, "earned": s.1, "profit": s.2, "scu": s.3, "n": s.4})
    };
    let now = chrono::Utc::now().timestamp_millis();
    json!({
        "today": sum(today_ms()),
        "week": sum(now - 7 * 86_400_000),
        "all": sum(0),
        "deals": deals.iter().zip(&made).rev().take(100).map(|(d, m)| json!({"ms": d.ms, "sell": d.sell, "name": d.name, "place": d.place, "scu": d.scu, "guessed": d.guessed, "total": d.total, "boxes": crate::boxes::say(&d.boxes), "profit": m})).collect::<Vec<_>>(),
    })
}

/// "What did I make trading today?"
pub fn spoken(dir: &Path) -> String {
    let deals = deals(dir);
    let made = profits(&deals);
    let say = |s: (f64, f64, f64, f64, usize), when: &str| {
        let mut l = format!("{when} you've sold cargo for {} aUEC and bought for {}.", aeuc(s.1), aeuc(s.0));
        if s.2.abs() >= 1.0 {
            l += &format!(" On what you bought and sold, that's {} {}.", aeuc(s.2.abs()), if s.2 < 0.0 { "lost" } else { "made" });
        }
        l
    };
    let t = sums(&deals, &made, today_ms());
    if t.4 > 0 {
        return say(t, "Today");
    }
    let w = sums(&deals, &made, chrono::Utc::now().timestamp_millis() - 7 * 86_400_000);
    if w.4 > 0 { format!("Nothing today. {}", say(w, "This week")) } else { "I haven't seen you trade any cargo this week.".into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUY: &str = "<2026-08-01T02:40:00.371Z> [Notice] <CEntityComponentCommodityUIProvider::SendCommodityBuyRequest> Sending SShopCommodityBuyRequest - playerId[200000000002] shopId[1] shopName[SCShop_Trdpst_Warehouse_OTLW_Int_B] kioskId[2] price[1134001.000000] shopPricePerCentiSCU[2835.000000] resourceGUID[c93a256a-66eb-41ef-a4eb-f14972976694] autoLoading[0] quantity[400.000000 cSCU] Cargo Box Data: boxSize[4.000000] | unitAmount[1] [Team_CoreGameplayFeatures][Shops][UI]";
    const SELL: &str = "<2026-12-22T09:54:38.425Z> [Notice] <CEntityComponentCommodityUIProvider::SendCommoditySellRequest> Sending SShopCommoditySellRequest - playerId[200000000002] shopId[1] shopName[SCShop_CommEx_TDD_NewBabbage] kioskId[2] amount[7920.000000] resourceGUID[db838bfc-b5a5-4ac3-bb09-ca4c3eb7f06e] autoLoading[0] quantity[1] transactionMode[Entities] Cargo Box Data:  [Team_CoreGameplayFeatures][Shops][UI]";

    #[test]
    fn reads_the_games_trade_lines() {
        let Some(LogEvent::Commodity { deal, pieces, .. }) = crate::gamelog::parse_line(BUY) else { panic!() };
        assert_eq!((deal.sell, deal.scu, deal.total, pieces), (false, 4.0, 1_134_001.0, 0));
        assert_eq!(deal.boxes, [(4, 1)]);
        assert_eq!(deal.id, "c93a256a-66eb-41ef-a4eb-f14972976694");
        let Some(LogEvent::Commodity { deal, pieces, .. }) = crate::gamelog::parse_line(SELL) else { panic!() };
        assert_eq!((deal.sell, deal.scu, deal.total, pieces), (true, 0.0, 7920.0, 1));
        // The loading of a shop's list isn't a trade.
        assert!(parse("<CEntityComponentCommodityUIProvider::LoadShopInventoryData> AddingCommodityBox - boxSize[1] boxSize[2]", 0).is_none());
    }

    #[test]
    fn a_sales_scu_from_its_price() {
        assert_eq!(scu_from_price(870_000.0 * 4.0, 1, 870_000.0), Some(4.0));
        // Off a little (UEX's price is a few days old), still the 32.
        assert_eq!(scu_from_price(32.0 * 30_500.0, 1, 30_000.0), Some(32.0));
        assert_eq!(scu_from_price(3.0 * 30_000.0, 1, 30_000.0), None);
        assert_eq!(scu_from_price(96.0 * 1000.0, 3, 1000.0), Some(96.0));
        // A hacking chip isn't cargo.
        assert_eq!(scu_from_price(7920.0, 1, 200_000.0), None);
        assert_eq!(scu_from_price(7920.0, 1, 0.0), None);
    }

    #[test]
    fn profit_is_over_what_it_cost_you() {
        let d = |sell, id: &str, scu: f64, total: f64| Deal { sell, id: id.into(), scu, total, ..Default::default() };
        let p = profits(&[d(false, "gold", 10.0, 1000.0), d(false, "gold", 10.0, 2000.0), d(true, "gold", 15.0, 3000.0), d(true, "ore", 8.0, 800.0), d(true, "gold", 10.0, 2000.0)]);
        // 10 at 100 and 5 at 200.
        assert_eq!(p[2], Some(1000.0));
        // Mined: no cost known, so no profit claimed.
        assert_eq!(p[3], None);
        // Half of the last ten were bought (5 at 200), half weren't.
        assert_eq!(p[4], Some(0.0));
    }

    #[test]
    fn kept_and_taken_back() {
        let dir = std::env::temp_dir().join(format!("ss-trades-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mk = |sell, ms, total| Deal { ms, sell, id: "x".into(), name: "Gold".into(), scu: 10.0, total, ..Default::default() };
        // (Other tests can leave a place behind, so only the start and the end are looked at.)
        assert!(note(&dir, &mk(false, 1_000, 100_000.0), 0).unwrap().starts_with("Bought 10 SCU of Gold for 100,000 aUEC"));
        assert_eq!(note(&dir, &mk(false, 1_000, 100_000.0), 0), None);
        let sold = note(&dir, &mk(true, 2_000, 130_000.0), 0).unwrap();
        assert!(sold.starts_with("Sold 10 SCU of Gold for 130,000 aUEC") && sold.ends_with(": +30,000 profit"), "{sold}");
        assert!(refused(&dir, 100_000, true).is_none());
        assert!(refused(&dir, 2_500, true).unwrap().contains("Gold"));
        *BOOK.lock().unwrap() = None;
        assert_eq!(deals(&dir).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
