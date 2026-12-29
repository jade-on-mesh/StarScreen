//! Money ledger: every change of your aUEC, as the game sends the balance, and what it was for.
//!
//! The balance says how much and when; the game's log, seconds before or after, says why: a contract
//! done, cargo sold, something bought, a fine. A change nothing explains is kept as "something else",
//! and you can say in the app what it was. Kept on this PC (`ledger.json`), LIVE and PTU apart.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};

use crate::fields_gen::id;
use crate::gamelog::LogEvent;
use crate::snapshot::Snapshot;
use crate::wire::Value;

pub const KINDS: [&str; 11] = ["contract", "trade", "shop", "service", "refinery", "insurance", "fine", "sent", "received", "away", "other"];
/// How long a change waits for the log to say what it was.
const WAIT_MS: i64 = 12_000;
/// How long a reason waits for its money; a contract's pay can take a while.
const REASON_MS: i64 = 25_000;
const CONTRACT_MS: i64 = 90_000;
const KEEP: usize = 5000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub ms: i64,
    /// aUEC: more or less than before.
    pub amount: i64,
    pub balance: i64,
    pub kind: String,
    #[serde(default)]
    pub what: String,
    #[serde(default)]
    pub place: String,
    /// The shop, as the game's log names it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shop: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Book {
    /// The balance last seen.
    balance: Option<i64>,
    entries: Vec<Entry>,
}

/// Something in the log that costs or brings money.
#[derive(Clone, Debug)]
struct Reason {
    ms: i64,
    kind: &'static str,
    what: String,
    /// aUEC, signed, when the log says; else only which way it goes.
    amount: Option<i64>,
    /// The same if the price was for one of them and not for all.
    each: Option<i64>,
    up: bool,
}

#[derive(Clone, Debug)]
struct Change {
    ms: i64,
    amount: i64,
    balance: i64,
    place: String,
    /// Hydrogen, quantum fuel and hull just before, and the most seen since.
    ship: [f32; 3],
    better: bool,
}

#[derive(Default)]
struct State {
    dir: PathBuf,
    channel: String,
    /// Which shop each thing was last bought at.
    shops: BTreeMap<String, String>,
    books: BTreeMap<String, Book>,
    /// The balance was seen since StarScreen started.
    seen: bool,
    zero_since: Option<i64>,
    ship: [f32; 3],
    changes: Vec<Change>,
    reasons: VecDeque<Reason>,
    /// Bought at a shop, waiting for its answer: shop, item, aUEC, how many.
    asked: VecDeque<(String, String, f64, u32)>,
    msn: Option<i32>,
    dirty: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(dir: &Path, f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().expect("ledger");
    if g.as_ref().is_none_or(|s| s.dir != dir) {
        let books = std::fs::read(dir.join("ledger.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        *g = Some(State { dir: dir.to_path_buf(), channel: "LIVE".into(), books, ..Default::default() });
    }
    let s = g.as_mut().expect("ledger");
    let r = f(s);
    if std::mem::take(&mut s.dirty) {
        match serde_json::to_vec(&s.books) {
            Ok(j) => {
                // Written beside it first: a ledger half written is a ledger lost.
                let tmp = s.dir.join("ledger.json.new");
                if let Err(e) = std::fs::write(&tmp, j).and_then(|()| std::fs::rename(&tmp, s.dir.join("ledger.json"))) {
                    tracing::warn!("ledger.json: {e}");
                }
            }
            Err(e) => tracing::warn!("ledger.json: {e}"),
        }
    }
    r
}

/// Which game this is: LIVE, PTU... Each has its own money.
pub fn set_channel(dir: &Path, name: &str) {
    with(dir, |s| {
        if !name.is_empty() && s.channel != name {
            s.channel = name.to_owned();
            s.seen = false;
            s.changes.clear();
        }
    });
}

/// A line of the game's log: kept if it's about money.
pub fn hear(dir: &Path, e: &LogEvent, now_ms: i64) {
    let r = |kind, what: String, amount: Option<i64>, up| Some(Reason { ms: now_ms, kind, what, amount, each: None, up });
    with(dir, |s| {
        let reason = match e {
            LogEvent::Commodity { deal, .. } => {
                let name = crate::gamedata::current().and_then(|g| g.commodities.get(&crate::gamedata::contract_key(&deal.id)).cloned()).unwrap_or_default();
                let scu = if deal.scu > 0.0 { format!("{:.0} SCU ", deal.scu) } else { String::new() };
                let total = deal.total.round() as i64;
                r("trade", format!("{}{}", scu, name).trim().to_owned(), Some(if deal.sell { total } else { -total }), deal.sell)
            }
            LogEvent::CommodityRefused { sell, .. } => {
                if let Some(i) = s.reasons.iter().rposition(|x| x.kind == "trade" && x.up == *sell) {
                    s.reasons.remove(i);
                }
                None
            }
            LogEvent::ShopBuy { shop, item, price, quantity, .. } => {
                s.asked.push_back((shop.clone(), item.clone(), *price, *quantity));
                if s.asked.len() > 8 {
                    s.asked.pop_front();
                }
                None
            }
            LogEvent::ShopResult { shop, ok, kind, .. } => {
                if kind != "Buying" {
                    if *ok { r("shop", "Sold".into(), None, true) } else { None }
                } else {
                    let i = s.asked.iter().position(|b| b.0 == *shop);
                    i.and_then(|i| s.asked.remove(i)).filter(|_| *ok).and_then(|(_, item, price, q)| {
                        let what = crate::gamedata::current().and_then(|g| g.item_name(&item).map(str::to_owned)).unwrap_or_else(|| crate::logbook::tidy_item(&item));
                        let label = if q > 1 { format!("{q} {what}") } else { what.clone() };
                        if s.shops.len() > 200 {
                            s.shops.clear();
                        }
                        s.shops.insert(label, shop.clone());
                        r("shop", if q > 1 { format!("{q} {what}") } else { what }, Some(-(price.round() as i64)), false).map(|x| Reason { each: (q > 1).then(|| -((price * f64::from(q)).round() as i64)), ..x })
                    })
                }
            }
            LogEvent::Claim { sent: true, .. } => r("insurance", String::new(), None, false),
            LogEvent::Notice { title, .. } if title.starts_with("Fined ") => {
                let n: String = title.chars().filter(char::is_ascii_digit).collect();
                r("fine", String::new(), n.parse::<i64>().ok().filter(|n| *n > 0).map(|n| -n), false)
            }
            LogEvent::Notice { title, .. } if title.starts_with("You sent ") => {
                // "You sent Kes: 5000 aUEC": who, and how much where it says.
                let rest = &title[9..];
                let who = rest.split([':', ' ']).next().unwrap_or("").to_owned();
                r("sent", who, None, false)
            }
            _ => None,
        };
        if let Some(x) = reason {
            s.reasons.push_back(x);
            if s.reasons.len() > 40 {
                s.reasons.pop_front();
            }
        }
    });
}

/// You said at a refinery panel that the money just spent was an order.
pub fn refinery(dir: &Path, amount: i64) {
    with(dir, |s| {
        let ch = s.channel.clone();
        if let Some(c) = s.changes.iter().rposition(|c| c.amount == -amount) {
            let c = s.changes.remove(c);
            s.write(c, "refinery", String::new());
        } else if let Some(e) = s.books.entry(ch).or_default().entries.iter_mut().rev().take(12).find(|e| e.amount == -amount && e.kind == "other") {
            e.kind = "refinery".into();
            s.dirty = true;
        }
    });
}

impl State {
    fn write(&mut self, c: Change, kind: &str, what: String) {
        let b = self.books.entry(self.channel.clone()).or_default();
        let mut ms = c.ms;
        while b.entries.iter().rev().take(20).any(|e| e.ms == ms) {
            ms += 1;
        }
        b.entries.push(Entry { ms, amount: c.amount, balance: c.balance, shop: if kind == "shop" { self.shops.get(&what).cloned().unwrap_or_default() } else { String::new() }, kind: kind.into(), what, place: c.place });
        b.entries.sort_by_key(|e| e.ms);
        if b.entries.len() > KEEP {
            let n = b.entries.len() - KEEP;
            b.entries.drain(..n);
        }
        self.dirty = true;
    }

    /// The reason for a change, taken off the list: one that says exactly this much, several of a
    /// kind that add up to it (bought one after the other), then one that only says which way.
    fn why(&mut self, c: &Change) -> Option<(&'static str, String)> {
        let near = |r: &Reason| c.ms - r.ms <= if r.kind == "contract" { CONTRACT_MS } else { REASON_MS } && r.ms - c.ms <= WAIT_MS;
        let same = |a: i64| (a - c.amount).abs() <= 2 + c.amount.abs() / 200;
        if let Some(i) = self.reasons.iter().position(|r| near(r) && (r.amount.is_some_and(same) || r.each.is_some_and(same))) {
            let r = self.reasons.remove(i)?;
            return Some((r.kind, r.what));
        }
        for kind in ["shop", "trade"] {
            let of: Vec<usize> = (0..self.reasons.len()).filter(|&i| near(&self.reasons[i]) && self.reasons[i].kind == kind && self.reasons[i].amount.is_some()).collect();
            if of.len() > 1 && same(of.iter().filter_map(|&i| self.reasons[i].amount).sum()) {
                let what = of.iter().map(|&i| self.reasons[i].what.clone()).collect::<Vec<_>>().join(", ");
                for i in of.into_iter().rev() {
                    self.reasons.remove(i);
                }
                return Some((kind, what));
            }
        }
        let i = self.reasons.iter().rposition(|r| near(r) && r.amount.is_none() && r.up == (c.amount > 0))?;
        let r = self.reasons.remove(i)?;
        Some((r.kind, r.what))
    }
}

/// Every live frame: the balance, and changes whose time to be explained is up.
pub fn tick(dir: &Path, snap: &Snapshot, now_ms: i64) {
    let balance = match snap.get(id::UEC) {
        Value::I64(n) => Some(*n),
        _ => None,
    };
    let f = |i| match snap.get(i) {
        Value::F32(v) if v.is_finite() => *v,
        _ => -1.0,
    };
    let ship = [f(id::H2_FUEL), f(id::QT_FUEL), f(id::HULL)];
    let done = match (snap.get(id::MSN_SEQ), snap.get(id::MSN_LAST)) {
        (Value::I32(n), Value::Str(l)) => Some((*n, l.strip_prefix("Complete|").map(str::to_owned))),
        _ => None,
    };
    let place = || {
        [id::LOC_PLACE, id::LOC_L3, id::LOC_L2]
            .iter()
            .find_map(|i| match snap.get(*i) {
                Value::Str(s) if !s.is_empty() => Some(s.clone()),
                _ => None,
            })
            .unwrap_or_default()
    };
    with(dir, |s| {
        if let Some((n, title)) = done {
            if s.msn.is_some_and(|m| m != n) {
                if let Some(t) = title {
                    s.reasons.push_back(Reason { ms: now_ms, kind: "contract", what: t, amount: None, each: None, up: true });
                }
            }
            s.msn = Some(n);
        }
        // Fuel or hull going up after money went: a service.
        for c in &mut s.changes {
            c.better |= (0..3).any(|i| ship[i] >= 0.0 && c.ship[i] >= 0.0 && ship[i] > c.ship[i] + 0.002);
        }
        if let Some(b) = balance {
            // Nothing at all is what the game sends while it loads: believed once it stays.
            let wait = b == 0 && now_ms - *s.zero_since.get_or_insert(now_ms) < 15_000;
            if b != 0 {
                s.zero_since = None;
            }
            if !wait {
                let ch = s.channel.clone();
                let was = s.books.entry(ch.clone()).or_default().balance;
                if was != Some(b) {
                    if let Some(w) = was {
                        let c = Change { ms: now_ms, amount: b - w, balance: b, place: if s.seen { place() } else { String::new() }, ship: s.ship, better: false };
                        if s.seen {
                            s.changes.push(c);
                        } else {
                            s.write(c, "away", String::new());
                        }
                    }
                    s.books.entry(ch).or_default().balance = Some(b);
                    s.dirty = true;
                }
                s.seen = true;
            }
        }
        s.ship = ship;
        while let Some(i) = s.changes.iter().position(|c| now_ms - c.ms >= WAIT_MS) {
            let c = s.changes.remove(i);
            let (kind, what) = match s.why(&c) {
                Some(w) => w,
                None if c.amount < 0 && c.better => ("service", String::new()),
                None => ("other", String::new()),
            };
            s.write(c, kind, what);
        }
        s.reasons.retain(|r| now_ms - r.ms < CONTRACT_MS + WAIT_MS);
    });
}

/// What you say a change was.
pub fn label(dir: &Path, ms: i64, kind: &str, what: &str) -> bool {
    let Some(kind) = KINDS.iter().find(|k| **k == kind) else { return false };
    with(dir, |s| {
        let ch = s.channel.clone();
        let Some(e) = s.books.entry(ch).or_default().entries.iter_mut().find(|e| e.ms == ms) else { return false };
        e.kind = (*kind).into();
        e.what = what.chars().filter(|c| !c.is_control()).take(80).collect::<String>().trim().to_owned();
        s.dirty = true;
        true
    })
}

/// The last time you bought something.
pub struct Bought {
    pub name: String,
    each: i64,
    place: String,
    shop: String,
}

impl Bought {
    /// "at Cubby Blast in Area18 for 5,888 aUEC each"
    pub fn said(&self) -> String {
        let at = shop_said(&self.shop);
        let at = if at.is_empty() { String::new() } else { format!("at {at} ") };
        let place = if self.place.is_empty() { String::new() } else { format!("in {} ", self.place) };
        format!("{at}{place}for {} aUEC", crate::logbook::group(self.each))
    }
    /// Whether the listings already have that place.
    pub fn listed(&self, shops: &[crate::itemfinder::Shop]) -> bool {
        let flat = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
        self.place.is_empty() || shops.iter().any(|s| flat(&s.place).contains(&flat(&self.place)))
    }
}

/// The shop's name from the log's ("SCShop_Entity_CubbyBlast_Area18"), for those it's plain in.
fn shop_said(s: &str) -> &'static str {
    [
        ("CubbyBlast", "Cubby Blast"), ("ConscientiousObjects", "Conscientious Objects"), ("Centermass", "Centermass"), ("KelTo", "Kel-To"), ("AstroArmada", "Astro Armada"), ("LiveFire", "Live Fire Weapons"), ("Skutters", "Skutters"),
        ("GarrityDefense", "Garrity Defense"), ("OmegaPro", "Omega Pro"), ("DumpersDepot", "Dumper's Depot"), ("Tammany", "Tammany and Sons"), ("Casaba", "Casaba Outlet"), ("NyxNax", "Nyx Nax"),
    ]
    .iter()
    .find(|(k, _)| s.contains(k))
    .map_or("", |(_, n)| n)
}

pub fn bought(dir: &Path, is_it: impl Fn(&str) -> bool) -> Option<Bought> {
    let (e, _, _) = entries(dir);
    e.iter().rev().filter(|e| e.kind == "shop" && e.amount < 0 && !e.what.contains(", ")).find_map(|e| {
        let (n, name) = match e.what.split_once(' ') {
            Some((n, rest)) if n.parse::<i64>().is_ok_and(|n| (2..1000).contains(&n)) => (n.parse().unwrap_or(1), rest),
            _ => (1, e.what.as_str()),
        };
        is_it(name).then(|| Bought { name: name.to_owned(), each: -e.amount / n, place: e.place.clone(), shop: e.shop.clone() })
    })
}

fn midnight(days_ago: i64) -> i64 {
    use chrono::TimeZone;
    let d = (chrono::Local::now() - chrono::Duration::days(days_ago)).date_naive().and_hms_opt(0, 0, 0).unwrap_or_default();
    chrono::Local.from_local_datetime(&d).earliest().map_or(0, |t| t.timestamp_millis())
}

/// In and out since `from`, and by kind: (in, out, kind -> (in, out)). What happened while StarScreen
/// wasn't there counts too: it's your money all the same.
fn sums(e: &[Entry], from: i64, to: i64) -> (i64, i64, BTreeMap<String, (i64, i64)>) {
    let mut s = (0, 0, BTreeMap::new());
    for e in e.iter().filter(|e| e.ms >= from && e.ms < to) {
        let k: &mut (i64, i64) = s.2.entry(e.kind.clone()).or_default();
        if e.amount > 0 {
            s.0 += e.amount;
            k.0 += e.amount;
        } else {
            s.1 -= e.amount;
            k.1 -= e.amount;
        }
    }
    s
}

fn entries(dir: &Path) -> (Vec<Entry>, Option<i64>, String) {
    with(dir, |s| {
        let ch = s.channel.clone();
        let b = s.books.entry(ch.clone()).or_default();
        (b.entries.clone(), b.balance, ch)
    })
}

/// For the app: the balance, sums for `days` (0: all), each day's, and the changes, newest first.
pub fn report(dir: &Path, days: i64) -> J {
    let (e, balance, channel) = entries(dir);
    let from = if days > 0 { midnight(days - 1) } else { 0 };
    let s = sums(&e, from, i64::MAX);
    let per_day: Vec<J> = (0..14)
        .rev()
        .map(|d| {
            let (a, b) = (midnight(d), if d == 0 { i64::MAX } else { midnight(d - 1) });
            let s = sums(&e, a, b);
            json!({"ms": a, "in": s.0, "out": s.1})
        })
        .collect();
    json!({
        "balance": balance, "channel": channel, "in": s.0, "out": s.1, "kinds": s.2.iter().map(|(k, v)| json!({"kind": k, "in": v.0, "out": v.1})).collect::<Vec<_>>(),
        "days": per_day, "entries": e.iter().rev().filter(|e| e.ms >= from).take(200).collect::<Vec<_>>(), "n": e.iter().filter(|e| e.ms >= from).count(), "since": e.first().map(|e| e.ms),
    })
}

/// For the panels' Trade page: worked out again when something changed, and every half minute for the
/// time of day.
pub fn publish(dir: &Path, snap: &mut Snapshot) {
    use crate::fields_gen::id;
    use crate::wire::Value;
    type Out = ((usize, i64, Option<i64>), Option<std::time::Instant>, Vec<(u16, Value)>);
    static OUT: Mutex<Option<Out>> = Mutex::new(None);
    let key = with(dir, |s| {
        let ch = s.channel.clone();
        let b = s.books.entry(ch).or_default();
        (b.entries.len(), b.entries.last().map_or(0, |e| e.ms), b.balance)
    });
    let mut g = OUT.lock().expect("ledger out");
    if g.as_ref().is_none_or(|o| o.0 != key || o.1.is_none_or(|t| t.elapsed().as_secs() >= 30)) {
        let (e, balance, _) = entries(dir);
        let mut v = Vec::new();
        if let Some(b) = balance {
            let days: Vec<(i64, i64)> = (0..14).rev().map(|d| sums(&e, midnight(d), if d == 0 { i64::MAX } else { midnight(d - 1) })).map(|s| (s.0, s.1)).collect();
            v.push((id::MONEY_SUM, Value::Str(money_sum(b, &days))));
            v.push((id::MONEY_DAYS, Value::Str(day_bars(&days))));
        } else {
            v.push((id::MONEY_SUM, Value::Absent));
            v.push((id::MONEY_DAYS, Value::Absent));
        }
        let today = midnight(0);
        for i in 0..6 {
            v.push((id::MONEY_0 + i as u16, e.iter().rev().nth(i).map_or(Value::Absent, |e| Value::Str(money_row(e, today)))));
        }
        *g = Some((key, Some(std::time::Instant::now()), v));
    }
    for (f, v) in &g.as_ref().expect("ledger out").2 {
        snap.put(*f, v.clone());
    }
}

fn money_sum(balance: i64, days: &[(i64, i64)]) -> String {
    let t = days.last().copied().unwrap_or_default();
    format!("{balance}|{}|{}|{}|{}", t.0, t.1, days.iter().map(|d| d.0).sum::<i64>(), days.iter().map(|d| d.1).sum::<i64>())
}

/// Two characters a day, in and out, '0' to 'o' (63) of the most on any day; anything at all shows.
fn day_bars(days: &[(i64, i64)]) -> String {
    let most = days.iter().map(|d| d.0.max(d.1)).max().unwrap_or(0).max(1) as f64;
    let c = |n: i64| char::from(b'0' + if n <= 0 { 0 } else { ((n as f64 / most * 63.0).round() as u8).clamp(1, 63) });
    days.iter().flat_map(|d| [c(d.0), c(d.1)]).collect()
}

fn money_row(e: &Entry, today: i64) -> String {
    let when = chrono::DateTime::from_timestamp_millis(e.ms).map(|d| d.with_timezone(&chrono::Local).format(if e.ms >= today { "%H:%M" } else { "%-d %b" }).to_string()).unwrap_or_default();
    let what = if e.what.is_empty() {
        match e.kind.as_str() {
            "contract" => "Contract",
            "trade" => "Cargo",
            "shop" => "Shop",
            "service" => "Fuel and repairs",
            "refinery" => "Refining",
            "insurance" => "Insurance claim",
            "fine" => "Fine",
            "sent" => "Sent to someone",
            "received" => "From someone",
            "away" => "While StarScreen was off",
            _ => "Not known",
        }
    } else {
        &e.what
    };
    format!("{}|{}|{when}", e.amount, crate::wire::truncate_utf8(&what.replace('|', "/"), 38).trim_end())
}

/// The whole ledger for a spreadsheet.
pub fn csv(dir: &Path) -> String {
    let q = |s: &str| {
        // A cell that starts like a formula isn't one.
        let s = if s.starts_with(['=', '+', '-', '@']) { format!("'{s}") } else { s.to_owned() };
        format!("\"{}\"", s.replace('"', "\"\""))
    };
    let mut out = String::from("Time,aUEC,Balance,Kind,What,Place\r\n");
    for e in entries(dir).0 {
        let t = chrono::DateTime::from_timestamp_millis(e.ms).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default();
        out += &format!("{t},{},{},{},{},{}\r\n", e.amount, e.balance, e.kind, q(&e.what), q(&e.place));
    }
    out
}

fn say_kind(k: &str) -> &'static str {
    match k {
        "contract" => "contracts",
        "trade" => "cargo",
        "shop" => "shops",
        "service" => "fuel and repairs",
        "refinery" => "refining",
        "insurance" => "insurance claims",
        "fine" => "fines",
        "sent" => "money you sent",
        "received" => "money you got from others",
        "away" => "changes while I wasn't running",
        _ => "things I couldn't place",
    }
}

/// "How much money did I make today?", "Where did my money go?"
pub fn spoken(dir: &Path, spent: bool) -> String {
    let (e, balance, _) = entries(dir);
    let g = |n: i64| crate::logbook::group(n);
    let Some(balance) = balance else { return "I haven't seen your balance yet. It comes in once you're in the game.".into() };
    let (when, s) = match sums(&e, midnight(0), i64::MAX) {
        s if s.0 + s.1 > 0 => ("Today", s),
        _ => ("In the last seven days", sums(&e, midnight(6), i64::MAX)),
    };
    if s.0 + s.1 == 0 {
        return format!("Nothing's come in or gone out this week. You have {} aUEC.", g(balance));
    }
    let mut top: Vec<(&String, i64)> = s.2.iter().map(|(k, v)| (k, if spent { v.1 } else { v.0 })).filter(|x| x.1 > 0).collect();
    top.sort_by_key(|x| -x.1);
    let most = top.iter().take(3).map(|(k, n)| format!("{} for {}", g(*n), say_kind(k))).collect::<Vec<_>>().join(", ");
    let most = if most.is_empty() { String::new() } else { format!(": {most}") };
    if spent {
        return format!("{when} you've spent {} aUEC{most}. You have {} left.", g(s.1), g(balance));
    }
    let net = s.0 - s.1;
    format!("{when} {} aUEC came in{most}. With what you spent, you're {} {}. You have {}.", g(s.0), g(net.abs()), if net < 0 { "down" } else { "up" }, g(balance))
}

pub fn balance_spoken(dir: &Path) -> String {
    match entries(dir).1 {
        Some(b) => format!("You have {} aUEC.", crate::logbook::group(b)),
        None => "I haven't seen your balance yet. It comes in once you're in the game.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_for_the_panels() {
        assert_eq!(day_bars(&[(0, 0), (630, 1), (10, 315)]), "00o11P");
        assert_eq!(money_sum(500, &[(10, 4), (7, 2)]), "500|7|2|17|6");
        let e = Entry { ms: chrono::Utc::now().timestamp_millis(), amount: -3500, kind: "fine".into(), ..Default::default() };
        assert!(money_row(&e, 0).starts_with("-3500|Fine|"));
    }

    // The ledger is one for the whole program: these tests take turns.
    static TURN: Mutex<()> = Mutex::new(());

    fn fresh(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ss-ledger-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn at(uec: i64) -> Snapshot {
        let mut s = Snapshot::empty();
        s.put(id::UEC, Value::I64(uec));
        s
    }
    fn got(d: &Path) -> Vec<(i64, String, String)> {
        entries(d).0.iter().map(|e| (e.amount, e.kind.clone(), e.what.clone())).collect()
    }
    fn e(a: i64, k: &str, w: &str) -> (i64, String, String) {
        (a, k.into(), w.into())
    }

    #[test]
    fn says_what_money_was_for() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let d = fresh("why");
        let t = 1_798_000_000_000i64;
        tick(&d, &at(100_000), t);
        let deal = |sell, total| LogEvent::Commodity { utc_ms: 0, pieces: 0, deal: Box::new(crate::tradelog::Deal { sell, scu: 4.0, total, ..Default::default() }) };
        // The log first, then the money.
        hear(&d, &deal(false, 20_000.4), t + 1_000);
        tick(&d, &at(80_000), t + 2_000);
        // The money first, then the log.
        tick(&d, &at(110_000), t + 20_000);
        hear(&d, &deal(true, 30_000.0), t + 21_000);
        tick(&d, &at(110_000), t + 33_000);
        // A contract: its pay comes later, and only the title is known.
        let mut s = at(110_000);
        s.put(id::MSN_SEQ, Value::I32(1));
        s.put(id::MSN_LAST, Value::Str("Accepted|Haul".into()));
        tick(&d, &s, t + 40_000);
        s.put(id::MSN_SEQ, Value::I32(2));
        s.put(id::MSN_LAST, Value::Str("Complete|Lost Shipment Recovery".into()));
        tick(&d, &s, t + 41_000);
        s.put(id::UEC, Value::I64(155_500));
        tick(&d, &s, t + 80_000);
        tick(&d, &s, t + 93_000);
        // Two things bought at once, seen as one change.
        let buy = |i: &str, p| LogEvent::ShopBuy { utc_ms: 0, shop: "S".into(), item: i.into(), price: p, quantity: 1 };
        let ok = LogEvent::ShopResult { utc_ms: 0, shop: "S".into(), ok: true, kind: "Buying".into() };
        for (i, p) in [("medpen", 300.0), ("oxypen", 200.0)] {
            hear(&d, &buy(i, p), t + 100_000);
            hear(&d, &ok, t + 100_500);
        }
        s.put(id::UEC, Value::I64(155_000));
        tick(&d, &s, t + 101_000);
        // Nothing in the log: something else; or fuel, when the tank fills up.
        s.put(id::UEC, Value::I64(154_000));
        tick(&d, &s, t + 120_000);
        s.put(id::H2_FUEL, Value::F32(0.4));
        tick(&d, &s, t + 135_000);
        s.put(id::UEC, Value::I64(153_000));
        tick(&d, &s, t + 136_000);
        s.put(id::H2_FUEL, Value::F32(1.0));
        tick(&d, &s, t + 140_000);
        tick(&d, &s, t + 150_000);
        let g = got(&d);
        assert_eq!(g.len(), 6, "{g:?}");
        assert_eq!((g[0].0, g[0].1.as_str()), (-20_000, "trade"));
        assert_eq!((g[1].0, g[1].1.as_str()), (30_000, "trade"));
        assert_eq!(g[2], e(45_500, "contract", "Lost Shipment Recovery"));
        assert_eq!((g[3].0, g[3].1.as_str()), (-500, "shop"));
        assert!(g[3].2.contains(", "), "{g:?}");
        assert_eq!(g[4], e(-1000, "other", ""));
        assert_eq!(g[5], e(-1000, "service", ""));
        // Every aUEC accounted for.
        assert_eq!(g.iter().map(|x| x.0).sum::<i64>(), 53_000);
        let first = entries(&d).0[4].ms;
        assert!(label(&d, first, "refinery", "Quantainium"));
        assert!(!label(&d, first, "nonsense", ""));
        assert_eq!(got(&d)[4], e(-1000, "refinery", "Quantainium"));
        assert!(csv(&d).lines().count() == 7);
        // Where something was bought, from the shop's name in the log.
        let buy = LogEvent::ShopBuy { utc_ms: 0, shop: "SCShop_Entity_CubbyBlast_Area18".into(), item: "test_railgun_mag".into(), price: 123_648.0, quantity: 21 };
        hear(&d, &buy, t + 200_000);
        hear(&d, &LogEvent::ShopResult { utc_ms: 0, shop: "SCShop_Entity_CubbyBlast_Area18".into(), ok: true, kind: "Buying".into() }, t + 200_500);
        s.put(id::UEC, Value::I64(153_000 - 123_648));
        s.put(id::LOC_PLACE, Value::Str("Area18".into()));
        tick(&d, &s, t + 201_000);
        tick(&d, &s, t + 215_000);
        let b = bought(&d, |n| n.to_lowercase().contains("railgun")).expect("bought");
        assert_eq!(b.said(), "at Cubby Blast in Area18 for 5,888 aUEC");
        assert!(bought(&d, |n| n.contains("Gladius")).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn away_zero_and_ptu() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let d = fresh("away");
        let t = 1_798_000_000_000i64;
        tick(&d, &at(5_000), t);
        // Nothing while the game loads isn't you losing everything.
        tick(&d, &at(0), t + 1_000);
        tick(&d, &at(5_000), t + 9_000);
        assert!(got(&d).is_empty());
        // Another day: what changed in between is one line.
        *STATE.lock().unwrap() = None;
        tick(&d, &at(9_000), t + 90_000_000);
        assert_eq!(got(&d), [e(4_000, "away", "")]);
        // The test server has its own money.
        set_channel(&d, "PTU");
        tick(&d, &at(20_000_000), t + 90_100_000);
        assert!(got(&d).is_empty());
        set_channel(&d, "LIVE");
        tick(&d, &at(9_000), t + 90_200_000);
        assert_eq!(got(&d).len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_formula_in_a_spreadsheet() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let d = fresh("csv");
        tick(&d, &at(100), 1_798_000_000_000);
        tick(&d, &at(90), 1_798_000_010_000);
        tick(&d, &at(90), 1_798_000_030_000);
        let ms = entries(&d).0[0].ms;
        label(&d, ms, "other", "=HYPERLINK(\"x\")");
        assert!(csv(&d).contains("\"'=HYPERLINK(\"\"x\"\")\""), "{}", csv(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}
