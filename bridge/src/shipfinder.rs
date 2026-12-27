//! Where to buy a ship, a bike or a ground vehicle in the game: from UEX (uexcorp.space, the
//! community's market data). Cornerstone's item finder lists what fits in a shop, not what's
//! parked outside it.
//!
//! The lists are fetched whole and searched on this PC: UEX isn't told what you asked for.
//! Spoken names come out spelled every which way ("Knox" for the Nox), so names are matched by
//! how they sound too.

use anyhow::Result;
use serde_json::Value as J;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const UEX: &str = "https://api.uexcorp.uk/2.0";

#[derive(Clone, Debug, PartialEq)]
pub struct Dealer {
    /// "Astro Armada", "Area 18", "Stanton"
    pub shop: String,
    pub place: String,
    pub system: String,
    pub price: u64,
}

#[derive(Clone, Debug)]
pub struct Vehicle {
    pub name: String,
    /// With its maker: "Aopoa Nox".
    pub full: String,
    /// Cheapest first.
    pub dealers: Vec<Dealer>,
}

static LIST: Mutex<Option<(Instant, Arc<Vec<Vehicle>>)>> = Mutex::new(None);

fn text<'a>(v: &'a J, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("").trim()
}
fn num(v: &J, k: &str) -> f64 {
    v[k].as_f64().or_else(|| v[k].as_str().and_then(|s| s.parse().ok())).unwrap_or(0.0)
}

/// Joins UEX's three lists: the vehicles, what each dealer asks for them, and where dealers are.
pub fn join(vehicles: &[J], prices: &[J], terminals: &[J]) -> Vec<Vehicle> {
    let at: std::collections::HashMap<i64, &J> = terminals.iter().filter_map(|t| Some((t["id"].as_i64()?, t))).collect();
    let mut sold: std::collections::HashMap<i64, Vec<Dealer>> = Default::default();
    for p in prices {
        let (Some(v), Some(t)) = (p["id_vehicle"].as_i64(), p["id_terminal"].as_i64().and_then(|t| at.get(&t))) else { continue };
        let price = if num(p, "price_buy") > 0.0 { num(p, "price_buy") } else { num(p, "price") } as u64;
        if price == 0 {
            continue;
        }
        // "New Deal - Teasa Spaceport - Lorville": the shop, then where, the town last.
        let name = text(t, "name");
        let mut parts = name.split(" - ").map(str::trim);
        let shop = parts.next().unwrap_or(name).to_owned();
        let place = parts.last().unwrap_or("").to_owned();
        let d = Dealer { shop, place, system: text(t, "star_system_name").to_owned(), price };
        let list = sold.entry(v).or_default();
        if !list.contains(&d) {
            list.push(d);
        }
    }
    vehicles
        .iter()
        .filter_map(|v| {
            let name = text(v, "name").to_owned();
            let full = if text(v, "name_full").is_empty() { name.clone() } else { text(v, "name_full").to_owned() };
            let mut dealers = sold.remove(&v["id"].as_i64()?).unwrap_or_default();
            dealers.sort_by_key(|d| d.price);
            (!name.is_empty()).then_some(Vehicle { name, full, dealers })
        })
        .collect()
}

/// The list, fetched again after half a day.
fn list() -> Result<Arc<Vec<Vehicle>>> {
    if let Some((t, l)) = LIST.lock().expect("ships").as_ref() {
        if t.elapsed() < Duration::from_secs(12 * 3600) {
            return Ok(Arc::clone(l));
        }
    }
    let l = Arc::new(join(
        &crate::trade::get(&format!("{UEX}/vehicles"))?,
        &crate::trade::get(&format!("{UEX}/vehicles_purchases_prices_all"))?,
        &crate::trade::get(&format!("{UEX}/terminals?type=vehicle_buy"))?,
    ));
    tracing::info!("ships for sale: {} vehicles from UEX, {} of them sold in the game", l.len(), l.iter().filter(|v| !v.dealers.is_empty()).count());
    // No dealer at all isn't an answer: it's a list that didn't come through.
    anyhow::ensure!(l.iter().any(|v| !v.dealers.is_empty()), "no dealers in its lists");
    *LIST.lock().expect("ships") = Some((Instant::now(), Arc::clone(&l)));
    Ok(l)
}

fn words(s: &str) -> Vec<String> {
    let s = s.to_lowercase().replace('’', "'").replace("'s", "");
    let mut w: Vec<String> = s.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>().split_whitespace().map(str::to_owned).collect();
    // "Mark two" is written "Mk II".
    for i in 0..w.len() {
        if w[i] == "mark" {
            w[i] = "mk".into();
        }
        if i > 0 && w[i - 1] == "mk" {
            let r = match w[i].as_str() {
                "1" | "one" => "i",
                "2" | "two" | "to" | "too" => "ii",
                "3" | "three" => "iii",
                "4" | "four" | "for" => "iv",
                x => x,
            };
            w[i] = r.to_owned();
        }
    }
    w
}

/// How a word sounds, roughly: "knox", "nocks" and "nox" come out the same.
fn sound(w: &str) -> String {
    let w = w.strip_prefix("kn").map_or_else(|| w.to_owned(), |r| format!("n{r}"));
    let w = w.replace("ck", "k").replace("ph", "f").replace('x', "ks").replace('c', "k").replace('z', "s").replace('y', "i");
    let mut out = String::new();
    for c in w.chars() {
        if !out.ends_with(c) || c.is_ascii_digit() {
            out.push(c);
        }
    }
    out
}

const FILLER: &[&str] = &["a", "an", "the", "some", "my", "own", "new", "one", "ship", "ships", "spaceship", "bike", "hoverbike", "vehicle", "please"];

/// The vehicles a name means: one, or a family ("Cutlass"). Every word said has to be in the
/// name: "Cutlass paint" is something for the item finder.
pub fn find<'a>(all: &'a [Vehicle], what: &str) -> Vec<&'a Vehicle> {
    let q: Vec<String> = words(what).into_iter().filter(|w| !FILLER.contains(&w.as_str())).collect();
    if q.is_empty() {
        return Vec::new();
    }
    let fits = |same: &dyn Fn(&str, &str) -> bool| -> Vec<&'a Vehicle> {
        let (mut exact, mut some) = (Vec::new(), Vec::new());
        for v in all {
            let (n, f) = (words(&v.name), words(&v.full));
            if same(&q.concat(), &n.concat()) || same(&q.concat(), &f.concat()) {
                exact.push(v);
            } else if q.iter().all(|w| f.iter().any(|x| same(w, x))) && q.iter().any(|w| n.iter().any(|x| same(w, x))) {
                some.push(v);
            }
        }
        if exact.is_empty() { some } else { exact }
    };
    let as_said = fits(&|a, b| a == b);
    if as_said.is_empty() { fits(&|a, b| sound(a) == sound(b)) } else { as_said }
}

fn auec(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{out} aUEC")
}

fn at(d: &Dealer) -> String {
    let place = if d.place.is_empty() { String::new() } else { format!(" in {}", d.place) };
    let sys = if d.system.is_empty() { String::new() } else { format!(", {}", d.system) };
    format!("{}{place}{sys}", d.shop)
}

/// What's said, and the card's title and lines.
pub fn answer(found: &[&Vehicle]) -> Option<(String, String, Vec<String>)> {
    let row = |left: String, d: &Dealer| format!("{left}|{}", auec(d.price));
    match found {
        [] => None,
        [v] if v.dealers.is_empty() => Some((format!("The {} isn't sold at any dealer in the game that I know of.", v.full), v.full.clone(), vec!["Not sold in the game|--".into()])),
        [v] => {
            let d = &v.dealers;
            let mut say = format!("You can buy the {} at {}, for {}.", v.full, at(&d[0]), auec(d[0].price));
            match d.len() {
                1 => {}
                2 => say += &format!(" {} has it too, for {}.", at(&d[1]), auec(d[1].price)),
                n => say += &format!(" {} other dealers have it too.", n - 1),
            }
            Some((say, v.full.clone(), d.iter().take(4).map(|d| row(at(d), d)).collect()))
        }
        many => {
            let mut sold: Vec<&&Vehicle> = many.iter().filter(|v| !v.dealers.is_empty()).collect();
            sold.sort_by_key(|v| v.dealers[0].price);
            if sold.is_empty() {
                return Some((format!("None of those is sold at any dealer in the game that I know of. There's the {}.", many.iter().take(3).map(|v| v.name.clone()).collect::<Vec<_>>().join(", the ")), many[0].full.clone(), vec!["Not sold in the game|--".into()]));
            }
            let say = sold.iter().take(3).map(|v| format!("the {} at {} for {}", v.name, at(&v.dealers[0]), auec(v.dealers[0].price))).collect::<Vec<_>>().join("; ");
            let more = sold.len().saturating_sub(3);
            let say = format!("There's {say}.{}", if more > 0 { format!(" And {more} more kinds.") } else { String::new() });
            Some((say, format!("{} kinds for sale", sold.len()), sold.iter().take(4).map(|v| row(format!("{}, {}", v.name, v.dealers[0].place), &v.dealers[0])).collect()))
        }
    }
}

/// Looks a ship up and puts it on the panels. None: that's no ship.
pub fn look_up(what: &str) -> Option<String> {
    let all = match list() {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!("ships for sale: UEX can't be reached: {e:#}");
            return None;
        }
    };
    let (say, title, rows) = answer(&find(&all, what))?;
    crate::itemfinder::show_card(title, "Where it's sold".into(), rows, "UEX (uexcorp.space)".into());
    Some(say)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Vec<Vehicle> {
        let v = |id: i64, name: &str, full: &str| json!({"id": id, "name": name, "name_full": full});
        let p = |v: i64, t: i64, price: i64| json!({"id_vehicle": v, "id_terminal": t, "price_buy": price});
        join(
            &[v(1, "Nox", "Aopoa Nox"), v(2, "Nox Kue", "Aopoa Nox Kue"), v(3, "Cutlass Black", "Drake Cutlass Black"), v(4, "Cutlass Red", "Drake Cutlass Red"), v(5, "HoverQuad", "C.O. HoverQuad"), v(6, "Zeus Mk II CL", "RSI Zeus Mk II CL"), v(7, "Merchantman", "Banu Merchantman")],
            &[p(1, 10, 722925), p(3, 11, 2010960), p(4, 11, 2714796), p(4, 12, 2857680), p(4, 12, 2857680), p(5, 10, 56700), p(6, 11, 5000000), p(3, 99, 1), p(1, 11, 0)],
            &[json!({"id": 10, "name": "Astro Armada - Area 18", "star_system_name": "Stanton"}), json!({"id": 11, "name": "New Deal - Teasa Spaceport - Lorville", "star_system_name": "Stanton"}), json!({"id": 12, "name": "Buy and Fly - Checkmate", "star_system_name": "Pyro"})],
        )
    }

    #[test]
    fn a_nox_however_its_spelled() {
        let all = sample();
        for q in ["a Nox", "a Knox", "Nocks", "an Aopoa Nox", "a nox bike"] {
            let f = find(&all, q);
            assert_eq!(f.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["Nox"], "{q}");
        }
        assert_eq!(answer(&find(&all, "a Knox")).unwrap().0, "You can buy the Aopoa Nox at Astro Armada in Area 18, Stanton, for 722,925 aUEC.");
        assert_eq!(answer(&find(&all, "a Knox")).unwrap().2, ["Astro Armada in Area 18, Stanton|722,925 aUEC"]);
    }

    #[test]
    fn families_variants_and_things_that_are_no_ship() {
        let all = sample();
        assert_eq!(answer(&find(&all, "a cutlass")).unwrap().0, "There's the Cutlass Black at New Deal in Lorville, Stanton for 2,010,960 aUEC; the Cutlass Red at New Deal in Lorville, Stanton for 2,714,796 aUEC.");
        assert!(answer(&find(&all, "cutlass red")).unwrap().0.ends_with("for 2,714,796 aUEC. Buy and Fly in Checkmate, Pyro has it too, for 2,857,680 aUEC."));
        assert_eq!(find(&all, "a hover quad").len(), 1);
        assert_eq!(find(&all, "zeus mark two CL").len(), 1);
        assert!(answer(&find(&all, "a merchantman")).unwrap().0.contains("isn't sold"));
        for q in ["cutlass paint", "an Arclight pistol", "medpens", "drake", "a ship", ""] {
            assert!(find(&all, q).is_empty(), "{q}");
        }
    }
}
