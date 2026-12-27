//! What's waiting where you're going, before you get there: whether your ship fits the pads, what
//! you can do there and whose place it is. From UEX's lists of stations, outposts, cities and ships
//! (uexcorp.space), fetched whole (nothing about you goes out) and kept three days.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value as J;

const UEX: &str = "https://api.uexcorp.uk/2.0";
const KEEP_S: u64 = 3 * 86400;
const SIZES: [&str; 5] = ["XS", "S", "M", "L", "XL"];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub key: String,
    /// The short name, when it has one ("hurl1").
    pub nick: String,
    pub system: String,
    /// The pads there, as places in SIZES; empty: UEX doesn't say.
    pub pads: Vec<u8>,
    /// False: nowhere to land.
    pub landable: bool,
    pub has: Vec<String>,
    /// Who runs it, and whether weapons are off there.
    pub law: String,
    pub armistice: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Data {
    fetched: u64,
    pub places: Vec<Place>,
    /// Ships: the name, folded, and the pad it needs.
    pub ships: Vec<(String, u8)>,
}

static DATA: Mutex<Option<Arc<Data>>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

fn size(s: &str) -> Option<u8> {
    SIZES.iter().position(|x| x.eq_ignore_ascii_case(s.trim())).map(|i| i as u8)
}

fn text<'a>(j: &'a J, k: &str) -> &'a str {
    j[k].as_str().unwrap_or("").trim()
}

pub fn places_from(list: &[J]) -> Vec<Place> {
    list.iter()
        .filter(|p| !text(p, "name").is_empty() && p["is_decommissioned"].as_i64() != Some(1))
        .map(|p| {
            let on = |k: &str| p[k].as_i64() == Some(1);
            let mut pads: Vec<u8> = text(p, "pad_types").split(',').filter_map(size).collect();
            pads.sort_unstable();
            let has = [("has_refuel", "refuel"), ("has_repair", "repair"), ("has_clinic", "clinic"), ("has_refinery", "refinery"), ("has_trade_terminal", "trade"), ("has_shops", "shops"), ("has_freight_elevator", "freight elevator")];
            let law = [text(p, "jurisdiction_name"), text(p, "faction_name")].into_iter().find(|x| !x.is_empty()).unwrap_or("").replace("&apos;", "'").replace("&amp;", "&");
            Place {
                key: norm(text(p, "name")),
                nick: norm(text(p, "nickname")),
                system: text(p, "star_system_name").to_lowercase(),
                pads,
                landable: on("is_landable"),
                has: has.iter().filter(|(k, _)| on(k)).map(|(_, w)| (*w).to_owned()).collect(),
                law: if law == "United Empire of Earth" { "UEE".into() } else { law },
                armistice: on("is_armistice"),
            }
        })
        .collect()
}

pub fn ships_from(list: &[J]) -> Vec<(String, u8)> {
    let mut v: Vec<(String, u8)> = list
        .iter()
        .filter_map(|s| Some((s, size(text(s, "pad_type"))?)))
        .flat_map(|(s, p)| [norm(text(s, "name")), norm(text(s, "name_full"))].map(|n| (n, p)))
        .filter(|(n, _)| n.len() >= 2)
        .collect();
    v.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then(a.0.cmp(&b.0)));
    v.dedup();
    v
}

impl Data {
    /// A place by the name the star map or the game gives it.
    pub fn place(&self, name: &str) -> Option<&Place> {
        let n = norm(name);
        if n.len() < 4 {
            return None;
        }
        if let Some(p) = self.places.iter().find(|p| p.key == n) {
            return Some(p);
        }
        // "HUR-L1-A Green Glade Station" and "HUR-L1 Green Glade Station" are one; "Area18" is "Area 18".
        let b = n.as_bytes();
        if n.len() > 7 && b[3] == b'l' && b[4].is_ascii_digit() {
            let nick = &n[..5];
            return self.places.iter().find(|p| p.nick == nick || p.key.starts_with(nick));
        }
        let mut hit = self.places.iter().filter(|p| p.key.len() >= 6 && (p.key.starts_with(&n) || n.starts_with(&p.key)));
        // Only when there's no doubt which.
        hit.next().filter(|_| hit.next().is_none())
    }

    /// The pad a ship needs, by the name the game gives it ("RSI Zeus Mk II CL").
    pub fn pad_of(&self, ship: &str) -> Option<u8> {
        let n = norm(ship);
        self.ships.iter().find(|(s, _)| *s == n).or_else(|| self.ships.iter().find(|(s, _)| s.len() >= 4 && n.ends_with(s.as_str()))).map(|s| s.1)
    }
}

/// What the panel says about going there: "level|line" (0 just what's there, 1 your ship fits,
/// 2 it doesn't, or nowhere to land), and what you can do there.
pub fn lines(d: &Data, name: &str, ship: &str) -> Option<(u8, String, String)> {
    let p = d.place(name)?;
    let pads = p.pads.iter().map(|s| SIZES[*s as usize]).collect::<Vec<_>>().join(", ");
    let many = if p.pads.len() == 1 { "pad" } else { "pads" };
    let need = if ship.is_empty() { None } else { d.pad_of(ship) };
    let (level, fit) = match (p.landable, p.pads.last(), need) {
        (false, None, _) => (2, "No landing pad here".to_owned()),
        (_, Some(max), Some(n)) if n <= *max => (1, format!("Your ship fits: {many} {pads}")),
        (_, Some(_), Some(n)) => (2, format!("Too small for your ship: {many} {pads}, it needs {}", SIZES[n as usize])),
        (_, Some(_), None) => (0, format!("{}{} {pads}", many[..1].to_uppercase(), &many[1..])),
        _ => (0, String::new()),
    };
    let mut has = p.has.join(", ");
    if let Some(c) = has.get(..1).map(str::to_uppercase) {
        has.replace_range(..1, &c);
    }
    let law = [p.law.as_str(), if p.armistice { "armistice" } else { "" }].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ");
    let mut more = has;
    // Whose it is first when it won't all go on a line.
    if !law.is_empty() {
        more = if more.is_empty() { law } else { format!("{law}. {more}") };
    }
    (!fit.is_empty() || !more.is_empty()).then_some((level, fit, more))
}

/// Said when a course is set to somewhere your ship won't fit.
pub fn warning(d: &Data, name: &str, ship: &str) -> Option<String> {
    let (level, ..) = lines(d, name, ship)?;
    let p = d.place(name)?;
    if level != 2 {
        return None;
    }
    let word = |s: u8| ["extra small", "small", "medium", "large", "extra large"][s as usize];
    Some(match (p.pads.last(), d.pad_of(ship)) {
        (Some(max), Some(n)) => format!("Heads up: the biggest pad listed at {name} is {}, and this ship needs {}.", word(*max), word(n)),
        _ => format!("Heads up: there's no landing pad listed at {name}."),
    })
}

fn file(dir: &Path) -> PathBuf {
    dir.join("arrival.json")
}

fn now_s() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn fetch() -> anyhow::Result<Data> {
    let mut places = Vec::new();
    for e in ["space_stations", "outposts", "cities"] {
        places.extend(places_from(&crate::trade::get(&format!("{UEX}/{e}"))?));
    }
    Ok(Data { fetched: now_s(), places, ships: ships_from(&crate::trade::get(&format!("{UEX}/vehicles"))?) })
}

/// The lists, if they're here; asked for in the background when they aren't.
pub fn data() -> Option<Arc<Data>> {
    if let Some(d) = DATA.lock().expect("arrival").clone() {
        return Some(d);
    }
    if !BUSY.swap(true, Ordering::Relaxed) {
        std::thread::spawn(|| {
            let dir = crate::paths::data_dir();
            let kept: Data = std::fs::read(file(&dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            let fresh = now_s().saturating_sub(kept.fetched) < KEEP_S && !kept.places.is_empty();
            let d = if fresh {
                kept
            } else {
                match fetch() {
                    Ok(d) if !d.places.is_empty() => {
                        tracing::info!(places = d.places.len(), ships = d.ships.len(), "arrival check: from UEX");
                        let _ = std::fs::write(file(&dir), serde_json::to_vec(&d).unwrap_or_default());
                        d
                    }
                    r => {
                        tracing::warn!("arrival check: UEX can't be reached ({:?}), using what's kept", r.err().map(|e| e.to_string()));
                        kept
                    }
                }
            };
            if d.places.is_empty() {
                std::thread::sleep(std::time::Duration::from_secs(120));
            } else {
                *DATA.lock().expect("arrival") = Some(Arc::new(d));
            }
            BUSY.store(false, Ordering::Relaxed);
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn d() -> Data {
        Data {
            fetched: 0,
            places: places_from(&[
                json!({"name": "HUR-L1 Green Glade Station", "nickname": "HUR-L1", "star_system_name": "Stanton", "pad_types": "S,M,L", "is_landable": 1, "is_armistice": 1, "has_refuel": 1, "has_clinic": 1, "jurisdiction_name": "UEE"}),
                json!({"name": "ArcCorp Mining Area 045", "nickname": "ArcCorp 045", "pad_types": "M", "is_landable": 1, "faction_name": "United Empire of Earth", "has_trade_terminal": 1}),
                json!({"name": "ArcCorp Mining Area 048", "nickname": "ArcCorp 048", "is_landable": 1}),
                json!({"name": "Area 18", "is_landable": 1, "pad_types": null, "has_shops": 1, "faction_name": "People&apos;s Alliance"}),
                json!({"name": "Hidden Hollow", "is_landable": 0}),
            ]),
            ships: ships_from(&[
                json!({"name": "Zeus Mk II CL", "name_full": "RSI Zeus Mk II CL", "pad_type": "M"}),
                json!({"name": "Hammerhead", "name_full": "Aegis Hammerhead", "pad_type": "L"}),
                json!({"name": "Carrack", "pad_type": null}),
            ]),
        }
    }

    #[test]
    fn what_waits_there() {
        let d = d();
        let zeus = "RSI Zeus Mk II CL";
        assert_eq!(lines(&d, "HUR-L1-A Green Glade Station", zeus), Some((1, "Your ship fits: pads S, M, L".into(), "UEE, armistice. Refuel, clinic".into())));
        assert_eq!(lines(&d, "ArcCorp Mining Area 045", "Aegis Hammerhead"), Some((2, "Too small for your ship: pad M, it needs L".into(), "UEE. Trade".into())));
        // No pad size known for the ship: just the pads. None known for the place: just the services.
        assert_eq!(lines(&d, "ArcCorp Mining Area 045", "Anvil Carrack").unwrap().1, "Pad M");
        assert_eq!(lines(&d, "Area18", zeus), Some((0, String::new(), "People's Alliance. Shops".into())));
        assert_eq!(lines(&d, "Hidden Hollow", zeus).unwrap().0, 2);
        // Not sure which: nothing said.
        assert_eq!(lines(&d, "ArcCorp Mining Area", zeus), None);
        assert_eq!(lines(&d, "Daymar", zeus), None);
    }

    #[test]
    fn said_only_when_it_wont_fit() {
        let d = d();
        assert_eq!(warning(&d, "ArcCorp Mining Area 045", "RSI Zeus Mk II CL"), None);
        assert_eq!(warning(&d, "ArcCorp Mining Area 045", "Aegis Hammerhead").as_deref(), Some("Heads up: the biggest pad listed at ArcCorp Mining Area 045 is medium, and this ship needs large."));
    }
}
