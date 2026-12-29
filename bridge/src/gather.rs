//! What it takes to make or trade something: where each thing is found, and how many of it you have
//! as far as StarScreen has seen.
//!
//! Seen: what Game.log shows you storing, buying and carrying (inventory.rs), the materials you
//! entered in the app (storage.rs) and what's in your hold (hold.rs). The game never lists what you
//! own, so your own word on it (a tick, a number in the app) comes first.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::gamedata::GameData;

/// A body where something can be mined, salvaged or picked.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Spot {
    pub body: String,
    pub system: String,
    /// For the navigator: "body:12".
    pub key: String,
    /// How common it is there, percent.
    pub share: f64,
    pub dist_m: Option<f64>,
    pub dist: Option<String>,
}

pub struct Where {
    pub how: &'static str,
    pub spots: Vec<Spot>,
    /// The kinds of place it turns up as loot, and how rare it is there.
    pub loot: Vec<(String, String)>,
}

/// "Saldynium (Ore)" -> "saldynium".
pub fn base(item: &str) -> String {
    item.to_lowercase().replace(" (ore)", "").replace(" (raw)", "").trim().to_owned()
}

/// How you get it and where: mined, salvaged and harvested things from the game's harvest data,
/// the bodies nearest you first (or where it's most common); anything else is bought or looted.
pub fn where_to(gd: &GameData, item: &str) -> Where {
    let base = base(item);
    let sm = crate::starmap::DATA.lock().expect("starmap");
    let here = crate::navigator::VIEW.lock().expect("nav view").pos;
    let mut spots: Vec<Spot> = Vec::new();
    let mut how = "Buy or loot";
    for (code, list) in &gd.harvest {
        for h in list.iter().filter(|h| {
            let n = h.name.to_lowercase();
            n == base || (base.len() > 4 && (n.contains(&base) || base.contains(&n) && n.len() > 4))
        }) {
            let Some(c) = sm.containers.iter().find(|c| &c.code == code) else { continue };
            if spots.is_empty() {
                how = match h.kind { 'S' => "Mine (ship)", 'G' => "Mine (ROC)", 'F' => "Mine (by hand)", 'W' => "Salvage", _ => "Harvest" };
            }
            let d = here.map(|p| crate::navcore::dist(p, c.body.pos));
            spots.push(Spot { body: c.body.name.clone(), system: c.body.system.clone(), key: format!("body:{}", c.id), share: (f64::from(h.share) * 10.0).round() / 10.0, dist_m: d, dist: d.map(crate::navcore::fmt_dist) });
        }
    }
    spots.sort_by(|a, b| match (a.dist_m, b.dist_m) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        _ => b.share.total_cmp(&a.share),
    });
    spots.dedup_by(|a, b| a.body == b.body);
    spots.truncate(4);
    let mut loot = Vec::new();
    if spots.is_empty() {
        if let Some((_, rows)) = crate::loot::card_rows(&gd.loot, &gd.names, item, &|_| Vec::new()).filter(|(n, _)| n.eq_ignore_ascii_case(item)) {
            loot = rows.iter().take(3).filter_map(|r| r.split_once('|').map(|(a, b)| (a.to_owned(), b.to_owned()))).collect();
        }
    }
    Where { how, spots, loot }
}

/// Pieces and SCU seen, by name in small letters.
#[derive(Default)]
pub struct Seen {
    pieces: HashMap<String, u32>,
    scu: HashMap<String, f32>,
}

impl Seen {
    pub fn pieces(&self, item: &str) -> u32 {
        let (all, b) = (item.to_lowercase(), base(item));
        self.pieces.get(&all).or_else(|| self.pieces.get(&b)).copied().unwrap_or(0)
    }
    pub fn scu(&self, item: &str) -> f32 {
        self.scu.get(&base(item)).copied().unwrap_or(0.0)
    }
    pub fn gather(things: Vec<(String, u32)>, lots: Vec<(String, f32)>, hold: Vec<(String, f32)>) -> Seen {
        let mut s = Seen::default();
        for (n, c) in things {
            *s.pieces.entry(n.to_lowercase()).or_default() += c;
        }
        // The app's storage holds both: SCU of what comes by the SCU, pieces of the rest.
        for (n, a) in &lots {
            *s.pieces.entry(n.to_lowercase()).or_default() += a.max(0.0).floor() as u32;
        }
        for (n, a) in lots.into_iter().chain(hold) {
            *s.scu.entry(base(&n)).or_default() += a;
        }
        s
    }
}

/// What's been seen now; looked up again after a few seconds (there can be thousands of things).
pub fn seen() -> Arc<Seen> {
    static KEPT: Mutex<Option<(Instant, Arc<Seen>)>> = Mutex::new(None);
    if let Some((t, s)) = KEPT.lock().expect("seen").as_ref() {
        if t.elapsed() < Duration::from_secs(5) {
            return Arc::clone(s);
        }
    }
    let gd = crate::gamedata::current();
    let lots = crate::storage::all().into_iter().map(|l| (l.material, l.amount)).collect();
    let s = Arc::new(Seen::gather(crate::inventory::yours(gd.as_deref()), lots, crate::hold::aboard(&crate::paths::data_dir())));
    *KEPT.lock().expect("seen") = Some((Instant::now(), Arc::clone(&s)));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_you_have_adds_up() {
        let s = Seen::gather(vec![("Tundra Kopion Horn".into(), 3), ("tundra kopion horn".into(), 1), ("Saldynium (Ore)".into(), 7)], vec![("Hadanite".into(), 5.0), ("Iron".into(), 0.5)], vec![("Iron".into(), 2.0)]);
        assert_eq!((s.pieces("Tundra Kopion Horn"), s.pieces("Saldynium (Ore)"), s.pieces("Hadanite"), s.pieces("Water")), (4, 7, 5, 0));
        assert!((s.scu("Iron") - 2.5).abs() < 1e-6 && s.scu("Gold") == 0.0);
    }
}
