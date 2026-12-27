//! Starglance: shows your Starglance fleet's wingmates on the panels.
//!
//! Starglance (github.com/bradqui/starglance) is a separate app, with its own hub that your org
//! runs, which shares what each member chooses with their fleet. Its agent on this PC already
//! receives that fleet view; with `--starglance` the bridge reads it from the agent, on this PC
//! only (`127.0.0.1`), the way Starglance documents for "a tool of your own":
//!
//! 1. The agent proves it holds this PC's Starglance key (`%LOCALAPPDATA%\Starglance\local-secret`,
//!    readable by your Windows account only) by answering a random challenge on `/api/mode`.
//! 2. The bridge then opens `/ws/fleet` with a one-time proof made from the key. The key itself is
//!    never sent.
//!
//! The bridge never sends your telemetry anywhere. The only things it ever sends are your own answers
//! in your fleet's operation, when you press them or say them: "ready", and an objective done. What
//! your wingmates share is up to them, in their Starglance.

use std::collections::VecDeque;
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use ring::hmac;
use serde_json::Value as J;

use crate::fields_gen::id;
use crate::snapshot::Snapshot;
use crate::wire::{truncate_utf8, Value};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mate {
    pub name: String,
    /// Seconds since Starglance last heard from them (0 while live).
    pub age_s: u64,
    pub ship: String,
    pub place: String,
    pub hull: Option<f32>,
    pub shield: Option<f32>,
    pub status: String,
    pub alarm: String,
    /// The planet or moon they're at (or heading to), for the map.
    pub body: String,
    /// What else matters about them, worst first.
    pub more: Vec<String>,
}

/// Your fleet's operation: the one you're in, or the next you've signed up for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Op {
    pub id: i64,
    /// 0 to come, 1 forming, 2 running.
    pub state: u8,
    pub title: String,
    pub starts_ms: i64,
    /// "Escort, fighter pilot".
    pub part: String,
    /// Your team's next objective: its id and words; how many are done, of how many.
    pub todo: Option<(i64, String)>,
    pub done: (usize, usize),
    /// 0 no ready check, 1 waiting for you, 2 answered.
    pub ready: u8,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    /// 0 off, 1 connecting, 2 online, 3 problem.
    pub state: u8,
    /// The wing's name (or the fleet's), or what's wrong.
    pub title: String,
    pub mates: Vec<Mate>,
    pub op: Option<Op>,
    /// What happened, newest first: when (ms) and what.
    pub feed: Vec<(i64, String)>,
}

pub fn key_file() -> Option<PathBuf> {
    if let Some(h) = std::env::var_os("STARGLANCE_HOME") {
        return Some(PathBuf::from(h).join("local-secret"));
    }
    // On Linux, Starglance runs in Wine: its %LOCALAPPDATA% is inside the prefix.
    let all: Vec<PathBuf> = crate::paths::windows_local_app_data().into_iter().map(|l| l.join("Starglance").join("local-secret")).collect();
    all.iter().find(|f| f.is_file()).cloned().or_else(|| all.first().cloned())
}

fn read_key() -> Result<String> {
    let f = key_file().ok_or_else(|| anyhow!("Starglance isn't set up on this computer (set STARGLANCE_HOME to its folder)"))?;
    let k = std::fs::read_to_string(&f).map_err(|_| anyhow!("Starglance isn't set up on this computer"))?;
    let k = k.trim().to_owned();
    if k.len() < 32 || k.len() > 128 || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        bail!("Starglance's key file isn't readable");
    }
    Ok(k)
}

fn mac(key: &str, parts: &[&str]) -> String {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes());
    hmac::sign(&k, parts.join("\n").as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// What a genuine Starglance answers our challenge with.
pub fn server_proof(key: &str, port: u16, challenge: &str) -> String {
    mac(key, &["starglance local server", &port.to_string(), challenge])
}

/// The proof header for one request: `v1.<time>.<nonce>.<hmac>`.
pub fn request_proof(key: &str, port: u16, method: &str, path: &str, body: &[u8], ts: u64, nonce: &str) -> String {
    let body_hash: String = ring::digest::digest(&ring::digest::SHA256, body).as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let m = mac(key, &["starglance local request", &port.to_string(), &method.to_uppercase(), path, &ts.to_string(), nonce, &body_hash]);
    format!("v1.{ts}.{nonce}.{m}")
}

fn token(n: usize) -> String {
    use ring::rand::SecureRandom;
    let mut b = vec![0u8; n];
    ring::rand::SystemRandom::new().fill(&mut b).expect("random");
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    b.iter().map(|x| A[(*x as usize) % 64] as char).collect()
}

fn now_s() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Merges a Starglance patch: objects merge key by key, anything else replaces.
pub fn apply_patch(target: &mut J, patch: &J) {
    match (target.as_object_mut(), patch.as_object()) {
        (Some(t), Some(p)) => {
            for (k, v) in p {
                match t.get_mut(k) {
                    Some(old) if old.is_object() && v.is_object() => apply_patch(old, v),
                    _ => {
                        t.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        _ => *target = patch.clone(),
    }
}

fn frac(v: &J) -> Option<f32> {
    let x = v.as_f64()? as f32;
    Some(if x > 1.5 { x / 100.0 } else { x }.clamp(0.0, 1.0))
}

fn s<'a>(v: &'a J, k: &str) -> Option<&'a str> {
    v.get(k)?.as_str().filter(|s| !s.is_empty())
}

/// "3:48", "1:02:10".
fn clock(s: i64) -> String {
    let s = s.max(0);
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// The shields: the level, or (the game gives only the faces in 5.0) the faces together.
fn shields(ship: &J) -> Option<f32> {
    frac(&ship["shields"]["level"]).or_else(|| {
        let f: Vec<f32> = ship["shields"]["faces"].as_array()?.iter().filter_map(frac).collect();
        (!f.is_empty()).then(|| f.iter().sum::<f32>() / f.len() as f32)
    })
}

/// What else matters about someone, worst first. `shard`: the server you're on.
fn more_about(m: &J, shard: Option<&str>) -> Vec<String> {
    let (ship, loc, vit) = (&m["ship"], &m["location"], &m["vitals"]);
    let mut v = Vec::new();
    let lit = |l: &str, lv: &str| s(&ship["alerts"], l) == Some(lv);
    if lit("misl", "major") {
        v.push("Missile on them".to_owned());
    }
    if lit("hit", "major") {
        v.push("Under fire".to_owned());
    }
    if let Some(h) = vit["health"].as_f64().filter(|h| *h > 0.0 && *h < 0.5) {
        v.push(format!("Health {:.0}%", h * 100.0));
    }
    if let Some(i) = vit["injured"].get(0) {
        if let (Some(p), Some(sev)) = (s(i, "part"), s(i, "severity")) {
            if sev != "minor" {
                v.push(format!("{p} {}", if sev == "severe" { "badly hurt" } else { "hurt" }));
            }
        }
    }
    // Weak faces: the average hides one that's down.
    if let Some(f) = ship["shields"]["faces"].as_array() {
        let down = f.iter().filter_map(frac).filter(|x| *x < 0.1).count();
        if down > 0 && ship["shields"]["powered"].as_bool() != Some(false) {
            v.push(if down == f.len() { "Shields down".into() } else { format!("{down} of {} shield faces down", f.len()) });
        }
    }
    for (k, what) in [("h2_fuel", "Hydrogen"), ("qt_fuel", "Quantum fuel")] {
        if let Some(x) = ship[k].as_f64().filter(|x| *x < 0.15) {
            v.push(format!("{what} {:.0}%", x * 100.0));
        }
    }
    let g = &ship["guns"];
    if let (Some(r), Some(t)) = (g["ready"].as_i64(), g["total"].as_i64()) {
        if r < t && ship["power"]["weapons"].as_bool() == Some(true) {
            v.push(format!("{r} of {t} guns ready"));
        }
    }
    if let Some(d) = ship["countermeasures"]["decoy"].as_i64().filter(|d| *d < 6) {
        v.push(if d == 0 { "Out of decoys".into() } else { format!("{d} decoys left") });
    }
    if let (Some(a), Some(b)) = (shard, s(loc, "shard")) {
        if a != b {
            v.push("On another server".to_owned());
        }
    }
    let qt = &ship["qt"];
    if let Some(e) = qt["eta"].as_f64() {
        v.push(format!("Arrives in {}", clock(e as i64)));
    } else if let Some(x) = qt["calibration"].as_f64() {
        v.push(format!("Calibrating {:.0}%", x * 100.0));
    } else if let Some(x) = qt["spool"].as_f64() {
        v.push(format!("Spooling {:.0}%", x * 100.0));
    }
    if let Some(c) = loc["crime_stat"].as_i64().filter(|c| *c > 0) {
        v.push(format!("CrimeStat {c}"));
    }
    if ship.is_null() {
        if let Some(on) = s(&loc["aboard"], "ship") {
            v.push(match s(&loc["aboard"], "owner") {
                Some(o) if Some(o) != s(m, "handle") => format!("Aboard {o}'s {on}"),
                _ => format!("Aboard the {on}"),
            });
        }
    }
    if let Some(t) = s(&m["mission"], "title") {
        let (d, n) = (m["mission"]["objectives_done"].as_i64().unwrap_or(0), m["mission"]["objectives"].as_i64().unwrap_or(0));
        v.push(if n > 1 { format!("{t} {d}/{n}") } else { t.to_owned() });
    }
    v
}

/// One roster row as the panel shows it.
pub fn mate_from(m: &J, now_ms: u64, shard: Option<&str>) -> Mate {
    let name = s(m, "handle").or_else(|| s(m, "name")).unwrap_or("?").to_owned();
    let presence = s(m, "presence").unwrap_or("offline");
    let age_s = match presence {
        "live" => 0,
        _ => m.get("last_seen").and_then(J::as_u64).map_or(999, |t| now_ms.saturating_sub(t) / 1000),
    };
    let ship = &m["ship"];
    let loc = &m["location"];
    let route = &loc["route"];
    let en_route = s(route, "state") == Some("en_route");
    let place = if en_route {
        format!(">{}", s(route, "destination").unwrap_or("?"))
    } else {
        s(loc, "landing")
            .or_else(|| s(loc, "body"))
            .or_else(|| s(&loc["last_arrived"], "destination"))
            .or_else(|| s(loc, "system"))
            .or_else(|| s(loc, "jurisdiction"))
            .unwrap_or("")
            .to_owned()
    };
    let health = m["vitals"]["health"].as_f64();
    let status = if presence == "offline" {
        "OFF"
    } else if presence == "stale" {
        "STALE"
    } else if presence == "idle" {
        "NOT IN GAME"
    } else if health.is_some_and(|h| h <= 0.0) {
        "DOWN"
    } else if ship.is_null() {
        match s(m, "locomotion") {
            Some("eva") => "EVA",
            Some("foot") | Some("on_foot") | Some("walking") => "ON FOOT",
            _ => "",
        }
    } else if ship["quantum"].as_bool() == Some(true) || en_route {
        "QT"
    } else if ship["landed"].as_bool() == Some(true) {
        "LANDED"
    } else if ship["stealth"].as_bool() == Some(true) {
        "STEALTH"
    } else if matches!(s(m, "role"), Some("gunner" | "copilot" | "crew")) {
        match s(m, "role") {
            Some("gunner") => "GUNNER",
            Some("copilot") => "COPILOT",
            _ => "CREW",
        }
    } else {
        s(ship, "master_mode").unwrap_or("")
    };
    // The lights Starglance holds steady (a hit is on for a second before it counts), where the hub
    // sends them; else the worst lit right now.
    let alarm = match ship["alerts"].as_object() {
        Some(a) if a.values().any(|x| x == "major") => "major",
        Some(a) if a.values().any(|x| x == "minor") => "minor",
        Some(_) => "",
        None => s(ship, "alarm").unwrap_or(""),
    };
    Mate {
        name,
        age_s,
        ship: s(ship, "model").unwrap_or("").to_owned(),
        place,
        hull: frac(&ship["hull"]),
        shield: shields(ship),
        status: status.to_owned(),
        alarm: alarm.to_owned(),
        body: if en_route { s(route, "destination") } else { s(loc, "body").or_else(|| s(loc, "system")) }.unwrap_or("").to_owned(),
        more: if matches!(presence, "live" | "stale") { more_about(m, shard) } else { Vec::new() },
    }
}

/// An event in words: what the feed says, and whether it's worth saying aloud.
fn event_words(who: &str, kind: &str, d: &J) -> Option<(String, bool)> {
    let ship = |k: &str| s(d, k).unwrap_or("ship").to_owned();
    Some(match kind {
        "ship_lost" => (format!("{who} lost the {}", ship("ship")), true),
        "incapacitated" | "downed" => (format!("{who} is down"), true),
        "dead" | "death" => (format!("{who} died"), true),
        "kill" => (format!("{who} destroyed a {}", ship("target")), false),
        "hull_threshold" => (format!("{who}'s hull is below {:.0}%", d["below"].as_f64().map_or(0.0, |x| if x <= 1.0 { x * 100.0 } else { x })), true),
        "contract_complete" => (format!("{who} finished {}", s(d, "title").unwrap_or("a contract")), false),
        "quantum_arrived" => (format!("{who} arrived at {}", s(d, "destination")?), false),
        "quantum_blocked" => (format!("{who} was pulled out of quantum"), true),
        "injury" if s(d, "severity") == Some("severe") => (format!("{who} is badly hurt"), true),
        "op_ready_check" => ("Ready check. Are you ready?".into(), true),
        "op_phase" if s(d, "phase") == Some("running") => ("The operation is a go".into(), true),
        "op_phase" => ("Regroup".into(), true),
        "event_starting" => (format!("{} starts in half an hour", s(&d["op"], "title").unwrap_or("The operation")), true),
        "event_started" => (format!("{} is forming up", s(&d["op"], "title").unwrap_or("The operation")), true),
        "event_ended" => (format!("{} is over", s(&d["op"], "title").unwrap_or("The operation")), true),
        "event_cancelled" => (format!("{} is off", s(&d["op"], "title").unwrap_or("The operation")), true),
        "op_objective" => (format!("Objective done: {}", s(d, "objective")?), true),
        _ => return None,
    })
}

/// Your part in an operation. None: it isn't yours (not signed up, nor running it).
pub fn op_from(o: &J, me: &str) -> Option<Op> {
    let live = s(o, "state") == Some("live");
    if !live && s(o, "state") != Some("posted") {
        return None;
    }
    let mine = o["signups"].as_array()?.iter().find(|x| s(x, "member") == Some(me) && s(x, "answer") != Some("cant"));
    let runs = s(o, "commander") == Some(me) || s(o, "deputy") == Some(me);
    if mine.is_none() && !runs {
        return None;
    }
    let find = |list: &str, id: &J| o[list].as_array().and_then(|l| l.iter().find(|x| !id.is_null() && &x["id"] == id)).cloned().unwrap_or(J::Null);
    let slot = find("slots", mine.map_or(&J::Null, |m| &m["slot"]));
    let team = slot["wing"].clone();
    let mut part: Vec<String> = [s(&find("wings", &team), "name"), s(&slot, "role")].into_iter().flatten().map(str::to_owned).collect();
    if s(o, "commander") == Some(me) {
        part.push("commander".into());
    }
    // Your team's; with no team of your own (you run it, or the reserve), everyone's.
    let todo: Vec<&J> = o["objectives"].as_array().map(|l| l.iter().filter(|x| team.is_null() || x["wing"] == team || x["wing"].is_null()).collect()).unwrap_or_default();
    let asked = o["ready_check_at"].as_i64().filter(|_| live);
    let answered = mine.and_then(|m| m["ready_at"].as_i64());
    Some(Op {
        id: o["id"].as_i64()?,
        state: match (live, s(o, "phase")) {
            (false, _) => 0,
            (true, Some("running")) => 2,
            _ => 1,
        },
        title: s(o, "title").unwrap_or("Operation").to_owned(),
        starts_ms: o["starts_at"].as_i64().unwrap_or(0),
        part: part.join(", "),
        done: (todo.iter().filter(|x| !x["done_at"].is_null()).count(), todo.len()),
        todo: todo.iter().find(|x| x["done_at"].is_null()).and_then(|x| Some((x["id"].as_i64()?, s(x, "text")?.to_owned()))),
        ready: match (asked, mine) {
            (Some(a), Some(_)) => 1 + u8::from(answered.is_some_and(|r| r >= a)),
            _ => 0,
        },
    })
}

/// Starglance's fleet view, kept up to date from its messages.
#[derive(Default)]
pub struct Fleet {
    pub me: Option<String>,
    pub org: String,
    pub roster: J,
    pub wings: Vec<J>,
    pub ops: Vec<J>,
    /// What happened lately (ms, words, who), newest last.
    pub feed: VecDeque<(i64, String, String)>,
    /// To be said aloud.
    pub say: Vec<String>,
}

/// Something older than this is history: shown, not said.
const FRESH_MS: i64 = 45_000;

impl Fleet {
    /// The member's in-game name.
    fn who(&self, id: &str) -> String {
        let m = &self.roster[id];
        s(m, "handle").or_else(|| s(m, "name")).unwrap_or("Someone").to_owned()
    }

    fn my_wing(&self) -> Option<i64> {
        self.roster[self.me.as_deref()?]["wing"].as_i64()
    }

    /// One event from the feed, if it's about your wing (or, in none, your fleet) or the operation.
    fn event(&mut self, e: &J, fleet: bool, now_ms: i64) {
        let (Some(kind), Some(t)) = (s(e, "kind"), e["t"].as_i64()) else { return };
        let id = s(e, "member").unwrap_or("");
        if !id.is_empty() {
            let mine = self.my_wing();
            if self.me.as_deref() == Some(id) || (!fleet && mine.is_some() && self.roster[id]["wing"].as_i64() != mine) {
                return;
            }
        } else {
            // The hub's own, about an operation: only yours.
            let op = &e["data"]["op"]["id"];
            let me = self.me.clone().unwrap_or_default();
            if !self.ops.iter().any(|o| &o["id"] == op && op_from(o, &me).is_some()) && kind != "event_ended" && kind != "event_cancelled" {
                return;
            }
        }
        let Some((words, aloud)) = event_words(&self.who(id), kind, &e["data"]) else { return };
        if self.feed.iter().any(|f| f.1 == words && (f.0 - t).abs() < 20_000) {
            return;
        }
        if aloud && now_ms - t < FRESH_MS {
            self.say.push(format!("{words}{}", if words.ends_with('?') { "" } else { "." }));
        }
        self.feed.push_back((t, words, id.to_owned()));
        while self.feed.len() > 12 {
            self.feed.pop_front();
        }
    }

    /// The operation you're in, or the next one you've signed up for (within a day).
    pub fn op(&self, now_ms: i64) -> Option<Op> {
        let me = self.me.as_deref()?;
        let mut v: Vec<Op> = self.ops.iter().filter_map(|o| op_from(o, me)).filter(|o| o.state > 0 || (o.starts_ms - now_ms).abs() < 86_400_000).collect();
        v.sort_by_key(|o| (o.state == 0, o.starts_ms));
        v.into_iter().next()
    }

    pub fn absorb(&mut self, msg: &J, fleet: bool, now_ms: i64) -> Option<String> {
        match s(msg, "type")? {
            "hello" => {
                self.me = msg["me"]["id"].as_str().map(str::to_owned);
                self.org = s(msg, "org").unwrap_or("").to_owned();
            }
            "roster" => self.roster = msg["members"].clone(),
            "roster_delta" => apply_patch(&mut self.roster, &msg["patch"]),
            "wings" => self.wings = msg["wings"].as_array().cloned().unwrap_or_default(),
            "ops" => self.ops = msg["ops"].as_array().cloned().unwrap_or_default(),
            "event" => self.event(msg, fleet, now_ms),
            "history" => {
                for e in msg["events"].as_array().into_iter().flatten() {
                    self.event(e, fleet, now_ms);
                }
            }
            "unlinked" => return Some("This PC isn't in a Starglance fleet".into()),
            "error" => return Some(s(msg, "message").unwrap_or("Starglance can't reach the fleet hub").to_owned()),
            _ => {}
        }
        None
    }

    /// Whom to show: the people in your wing, or (with `fleet`, or when you're in no wing)
    /// everyone online, live first. At most six.
    pub fn view(&self, fleet: bool, now_ms: u64) -> View {
        let members: Vec<(&String, &J)> = self.roster.as_object().map(|o| o.iter().collect()).unwrap_or_default();
        let my_shard = self.me.as_ref().and_then(|me| s(&self.roster[me.as_str()]["location"], "shard").map(str::to_owned));
        let my_wing = self.me.as_ref().and_then(|me| members.iter().find(|(k, m)| *k == me || m["id"].as_str() == Some(me))).and_then(|(_, m)| m["wing"].as_i64());
        let wing_name = my_wing.and_then(|w| self.wings.iter().find(|x| x["id"].as_i64() == Some(w))).and_then(|w| s(w, "name").map(str::to_owned));
        let only_wing = !fleet && my_wing.is_some();
        let mut rows: Vec<(u8, Mate)> = members
            .iter()
            .filter(|(k, m)| self.me.as_deref() != Some(k.as_str()) && self.me.as_deref() != m["id"].as_str())
            .filter(|(_, m)| !only_wing || m["wing"].as_i64() == my_wing)
            .filter(|(_, m)| only_wing || s(m, "presence").is_some_and(|p| p != "offline"))
            .map(|(_, m)| {
                let rank = match s(m, "presence") {
                    Some("live") => 0,
                    Some("idle") => 1,
                    Some("stale") => 2,
                    _ => 3,
                };
                (rank, mate_from(m, now_ms, my_shard.as_deref()))
            })
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase())));
        let title = if only_wing {
            wing_name.unwrap_or_else(|| "Wing".into())
        } else if self.org.is_empty() {
            "Fleet".into()
        } else {
            self.org.clone()
        };
        View {
            state: 2,
            title,
            mates: rows.into_iter().take(6).map(|r| r.1).collect(),
            op: self.op(now_ms as i64),
            feed: self.feed.iter().rev().take(4).map(|f| (f.0, f.1.clone())).collect(),
        }
    }
}

pub struct Starglance {
    pub view: Arc<Mutex<View>>,
}

/// Lines to say about your wing, oldest first.
pub static SAY: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
/// Where Starglance is and which fleet, and the operation shown: for your answers.
static CONN: Mutex<Option<(u16, Option<String>)>> = Mutex::new(None);
static OP: Mutex<Option<Op>> = Mutex::new(None);

/// Sends one of your own answers in an operation to Starglance on this PC, which passes it to the hub.
fn answer(body: J) {
    let Some((port, hub)) = CONN.lock().expect("starglance").clone() else { return };
    std::thread::spawn(move || {
        let r = (|| -> Result<()> {
            let key = read_key()?;
            let path = format!("/api/fleet/op{}", hub.as_deref().map_or(String::new(), |h| format!("?hub={}", urlencode(h))));
            let bytes = serde_json::to_vec(&body)?;
            let proof = request_proof(&key, port, "POST", &path, &bytes, now_s(), &token(22));
            match ureq::post(&format!("http://127.0.0.1:{port}{path}")).timeout(Duration::from_secs(8)).set("Content-Type", "application/json").set("X-Starglance-Proof", &proof).send_bytes(&bytes) {
                Ok(_) => Ok(()),
                Err(ureq::Error::Status(_, r)) => bail!("{}", r.into_json::<J>().ok().and_then(|j| s(&j, "error").map(str::to_owned)).unwrap_or_else(|| "it was refused".into())),
                Err(e) => Err(e.into()),
            }
        })();
        if let Err(e) = r {
            tracing::warn!("starglance: your answer didn't go through: {e:#}");
            SAY.lock().expect("starglance").push_back("That didn't reach your fleet.".into());
        }
    });
}

/// "I'm ready": answers the ready check. What to say.
pub fn ready() -> &'static str {
    let Some(op) = OP.lock().expect("starglance").clone() else { return "There's no operation on." };
    if op.state == 0 {
        return "The operation hasn't started yet.";
    }
    answer(serde_json::json!({"action": "ready", "op": op.id, "ready": true}));
    "Told them you're ready."
}

/// "Objective done": ticks your team's next objective. What to say.
pub fn objective_done() -> String {
    let Some(op) = OP.lock().expect("starglance").clone().filter(|o| o.state > 0) else { return "There's no operation on.".into() };
    let Some((id, text)) = op.todo else { return "Your team has no objectives left.".into() };
    answer(serde_json::json!({"action": "objective", "op": op.id, "id": id, "done": true}));
    format!("Marked done: {text}.")
}

/// "How's my wing?", from the view.
pub fn report(v: &View) -> String {
    if v.state != 2 {
        return "I can't see your wing: Starglance isn't connected.".into();
    }
    let up: Vec<&Mate> = v.mates.iter().filter(|m| !matches!(m.status.as_str(), "OFF" | "NOT IN GAME")).collect();
    let mut out: Vec<String> = up
        .iter()
        .take(4)
        .map(|m| {
            let mut l = m.name.replace('_', " ");
            match (m.status.as_str(), m.ship.is_empty()) {
                ("DOWN", _) => l += " is down",
                ("STALE", _) => l += " has gone quiet",
                ("ON FOOT", _) => l += " is on foot",
                ("EVA", _) => l += " is outside",
                (_, false) => l += &format!(" is in a {}", m.ship),
                _ => l += " is in the game",
            }
            if let Some(to) = m.place.strip_prefix('>') {
                l += &format!(", on the way to {to}");
            } else if !m.place.is_empty() {
                l += &format!(" at {}", m.place);
            }
            if let Some(x) = m.shield.filter(|x| *x < 0.6) {
                l += &format!(", shields {:.0} percent", x * 100.0);
            }
            if let Some(w) = m.more.first() {
                l += &format!(", {}{}", w[..1].to_lowercase(), &w[1..]);
            }
            l + "."
        })
        .collect();
    if out.is_empty() {
        out.push("Nobody in your wing is in the game.".into());
    } else if up.len() > 4 {
        out.push(format!("And {} more.", up.len() - 4));
    }
    if let Some(o) = &v.op {
        out.push(match (o.state, &o.todo) {
            (0, _) => format!("{} is coming up.", o.title),
            (_, Some((_, t))) => format!("{} is on. Next: {t}.", o.title),
            _ => format!("{} is on.", o.title),
        });
    }
    out.join(" ")
}

pub static VIEW: Mutex<Option<View>> = Mutex::new(None);

impl Starglance {
    pub fn start(port: u16, hub: Option<String>, fleet: bool) -> Self {
        *CONN.lock().expect("starglance") = Some((port, hub.clone()));
        let view = Arc::new(Mutex::new(View { state: 1, title: "Starglance".into(), ..Default::default() }));
        let v = Arc::clone(&view);
        std::thread::spawn(move || loop {
            if let Err(e) = run(port, hub.as_deref(), fleet, &v) {
                tracing::info!("starglance: {e:#}");
                let mut w = v.lock().expect("starglance");
                w.state = 3;
                w.title = truncate_utf8(&format!("{e}"), 60).to_owned();
                w.mates.clear();
            }
            std::thread::sleep(Duration::from_secs(10));
        });
        Self { view }
    }

    pub fn publish(&self, snap: &mut Snapshot) {
        let v = self.view.lock().expect("starglance");
        *OP.lock().expect("starglance") = v.op.clone();
        *VIEW.lock().expect("starglance") = Some(v.clone());
        publish_view(&v, snap);
    }
}

pub fn publish_view(v: &View, snap: &mut Snapshot) {
    snap.put(id::WING_SRC, Value::U8(2));
    snap.put(id::WING_STATE, Value::U8(v.state));
    snap.put(id::WING_NAME, Value::Str(truncate_utf8(&v.title, 60).to_owned()));
    snap.put(id::WING_N, Value::I32(v.mates.iter().filter(|m| m.status != "OFF").count() as i32));
    let a = [id::WING0, id::WING1, id::WING2, id::WING3, id::WING4, id::WING5];
    let b = [id::WINGB0, id::WINGB1, id::WINGB2, id::WINGB3, id::WINGB4, id::WINGB5];
    let clean = |x: &str, n: usize| truncate_utf8(&x.replace('|', "/"), n).to_owned();
    let pct = |x: Option<f32>| x.map_or(String::new(), |f| format!("{f:.2}"));
    for i in 0..6 {
        match v.mates.get(i) {
            Some(m) => {
                snap.put(a[i], Value::Str(format!("{}|{}", clean(&m.name, 40), m.age_s.min(999))));
                // 63 bytes at most: ship and place share what's left after the numbers.
                let tail = format!("|{}|{}|{}|{}|{}", pct(m.hull), pct(m.shield), m.status, m.alarm, clean(&m.body, 16));
                let room = 63usize.saturating_sub(tail.len() + 1);
                let ship = clean(&m.ship, room / 2);
                let place = clean(&m.place, room - ship.len());
                snap.put(b[i], Value::Str(format!("{ship}|{place}{tail}")));
            }
            None => {
                snap.put(a[i], Value::Absent);
                snap.put(b[i], Value::Absent);
            }
        }
        // As many of the things that matter as fit on a line, worst first.
        let mut line = String::new();
        for x in v.mates.get(i).map(|m| m.more.as_slice()).unwrap_or_default() {
            let x = clean(x, 60);
            if line.is_empty() {
                line = x;
            } else if line.len() + x.len() + 2 <= 62 {
                line = format!("{line}. {x}");
            }
        }
        snap.put([id::WINGC0, id::WINGC1, id::WINGC2, id::WINGC3, id::WINGC4, id::WINGC5][i], if line.is_empty() { Value::Absent } else { Value::Str(line) });
    }
    let now_ms = now_s() as i64 * 1000;
    let op = v.op.as_ref();
    snap.put(id::WING_OP, op.map_or(Value::Absent, |o| Value::Str(format!("{}|{}|{}", o.state, clean(&o.title, 32), clean(&o.part, 26)))));
    snap.put(id::WING_OP_WHEN, op.map_or(Value::Absent, |o| Value::I32(((o.starts_ms - now_ms) / 1000 * if o.state == 0 { 1 } else { -1 }).clamp(0, 99 * 3600) as i32)));
    snap.put(id::WING_OP_TODO, op.and_then(|o| Some(Value::Str(format!("{}/{}|{}", o.done.0, o.done.1, clean(&o.todo.as_ref()?.1, 54))))).unwrap_or(Value::Absent));
    snap.put(id::WING_OP_READY, op.map_or(Value::Absent, |o| Value::U8(o.ready)));
    for (i, f) in [id::WING_EV0, id::WING_EV1].into_iter().enumerate() {
        snap.put(f, v.feed.get(i).map_or(Value::Absent, |(t, w)| Value::Str(format!("{}|{}", crate::extras::hhmm(*t), clean(w, 56)))));
    }
}

fn run(port: u16, hub: Option<&str>, fleet: bool, out: &Arc<Mutex<View>>) -> Result<()> {
    let key = read_key()?;
    // 1. Is it really this account's Starglance?
    let challenge = token(24);
    let mode: J = ureq::get(&format!("http://127.0.0.1:{port}/api/mode?challenge={challenge}"))
        .timeout(Duration::from_secs(3))
        .call()
        .map_err(|_| anyhow!("Starglance isn't running"))?
        .into_json()
        .context("Starglance's answer")?;
    let said = mode["proof"].as_str().unwrap_or("");
    let want = server_proof(&key, port, &challenge);
    let same = said.len() == want.len() && said.bytes().zip(want.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0;
    if !same {
        bail!("what's on port {port} isn't your Starglance");
    }
    // 2. The fleet stream, with a proof for this one request.
    let path = match hub {
        Some(h) => format!("/ws/fleet?hub={}", urlencode(h)),
        None => "/ws/fleet".to_owned(),
    };
    let proof = request_proof(&key, port, "GET", &path, b"", now_s(), &token(22));
    let mut req = tungstenite::client::IntoClientRequest::into_client_request(format!("ws://127.0.0.1:{port}{path}"))?;
    req.headers_mut().insert("X-Starglance-Proof", proof.parse()?);
    let stream = TcpStream::connect(("127.0.0.1", port)).context("connecting to Starglance")?;
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    let (mut ws, _) = tungstenite::client(req, stream).map_err(|e| anyhow!("Starglance refused the fleet view: {e}"))?;
    tracing::info!("starglance: reading the fleet view");
    let mut f = Fleet::default();
    loop {
        let msg = ws.read().map_err(|e| anyhow!("Starglance closed the fleet view: {e}"))?;
        let text = match msg {
            tungstenite::Message::Text(t) => t,
            tungstenite::Message::Close(_) => bail!("Starglance closed the fleet view"),
            _ => continue,
        };
        let Ok(j) = serde_json::from_str::<J>(&text) else { continue };
        let now = now_s() as i64 * 1000;
        if let Some(problem) = f.absorb(&j, fleet, now) {
            let mut w = out.lock().expect("starglance");
            *w = View { state: 3, title: problem, ..Default::default() };
            continue;
        }
        SAY.lock().expect("starglance").extend(f.say.drain(..));
        *out.lock().expect("starglance") = f.view(fleet, now as u64);
    }
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A made-up Starglance wing for the demo and the simulator.
pub fn demo_view(t: f32) -> View {
    let hit = t > 70.0 && t < 80.0;
    View {
        state: 2,
        title: "Red Wing".into(),
        mates: vec![
            Mate { name: "Vexa".into(), age_s: 0, ship: "F7C-M Super Hornet".into(), place: "Hurston".into(), hull: Some(if hit { 0.62 } else { 0.94 }), shield: Some(if hit { 0.18 } else { 0.9 }), status: "SCM".into(), alarm: if hit { "major".into() } else { String::new() }, body: "Hurston".into(), more: if hit { vec!["Under fire".into(), "2 of 4 shield faces down".into()] } else { vec!["Bounty: Kelis Roe 1/3".into()] } },
            Mate { name: "Ronin_77".into(), age_s: 0, ship: "Gladius".into(), place: if t < 40.0 { ">Everus Harbor".into() } else { "Everus Harbor".into() }, hull: Some(1.0), shield: Some(1.0), status: if t < 40.0 { "QT".into() } else { "NAV".into() }, alarm: String::new(), body: "Hurston".into(), more: if t < 40.0 { vec![format!("Arrives in {}", clock(40 - t as i64))] } else { vec!["Quantum fuel 9%".into()] } },
            Mate { name: "Mags".into(), age_s: 0, ship: "C2 Hercules".into(), place: "Lorville".into(), hull: Some(1.0), shield: Some(0.75), status: "LANDED".into(), alarm: String::new(), body: "Hurston".into(), more: vec!["CrimeStat 1".into()] },
            Mate { name: "Kestrel".into(), age_s: 140, ship: String::new(), place: "Port Tressler".into(), hull: None, shield: None, status: "STALE".into(), alarm: String::new(), body: "Crusader".into(), more: vec!["On another server".into()] },
        ],
        op: Some(Op {
            id: 7,
            state: if t < 20.0 { 1 } else { 2 },
            title: "Cargo night".into(),
            starts_ms: (now_s() as i64 - 1500) * 1000,
            part: "Escort, fighter pilot".into(),
            todo: Some((3, if t < 60.0 { "Clear the route to Everus Harbor".into() } else { "See the Hercules down safely".into() })),
            done: (if t < 60.0 { 1 } else { 2 }, 4),
            ready: if t < 10.0 { 1 } else if t < 20.0 { 2 } else { 0 },
        }),
        feed: vec![(now_s() as i64 * 1000 - 60_000, "Vexa destroyed a Cutlass Black".into()), (now_s() as i64 * 1000 - 240_000, "Mags arrived at Lorville".into())],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn proofs_match_starglance() {
        // Reference values computed with Starglance's own localcall.py.
        let key = "k".repeat(43);
        assert_eq!(server_proof(&key, 8740, "abcdefghijklmnop"), "60941039c48dbf5120950d5aefc4fb82631d01b1543f33f460b56e187cf84c0e");
        let p = request_proof(&key, 8740, "get", "/ws/fleet", b"", 1_700_000_000, "nonce_nonce_nonce_xx");
        let parts: Vec<&str> = p.split('.').collect();
        assert_eq!(parts[0], "v1");
        assert_eq!(parts[1], "1700000000");
        assert_eq!(parts[2], "nonce_nonce_nonce_xx");
        assert_eq!(parts[3], "1cfae6c82604ef5f9a37402b11203b860edf462527ad63525a1806a887dc94ac");
    }

    #[test]
    fn patches_merge() {
        let mut t = json!({"a": {"x": 1, "y": 2}, "b": 1});
        apply_patch(&mut t, &json!({"a": {"y": 3}, "c": null}));
        assert_eq!(t, json!({"a": {"x": 1, "y": 3}, "b": 1, "c": null}));
    }

    #[test]
    fn wing_view_from_roster() {
        let mut f = Fleet::default();
        f.absorb(&json!({"type": "hello", "me": {"id": "u1", "name": "Jade"}, "org": "Test Wing"}), false, 1_030_000);
        f.absorb(&json!({"type": "wings", "wings": [{"id": 7, "name": "Red Wing", "tag": "RED"}]}), false, 1_030_000);
        f.absorb(&json!({"type": "roster", "members": {
            "u1": {"id": "u1", "name": "Jade", "wing": 7, "presence": "live"},
            "u2": {"id": "u2", "name": "vexa", "handle": "Vexa", "wing": 7, "presence": "live",
                   "ship": {"model": "Gladius", "hull": 0.9, "shields": {"level": 0.5}, "master_mode": "SCM", "alarm": "major"},
                   "location": {"system": "Stanton", "body": "Hurston", "route": null}},
            "u3": {"id": "u3", "name": "Mags", "wing": 7, "presence": "stale", "last_seen": 1_000_000, "ship": null,
                   "location": {"system": "Stanton", "route": {"destination": "ArcCorp", "state": "en_route"}}},
            "u4": {"id": "u4", "name": "Other", "wing": 2, "presence": "live"}
        }}), false, 1_030_000);
        let v = f.view(false, 1_030_000);
        assert_eq!(v.title, "Red Wing");
        assert_eq!(v.mates.len(), 2);
        assert_eq!(v.mates[0].name, "Vexa");
        assert_eq!(v.mates[0].place, "Hurston");
        assert_eq!(v.mates[0].status, "SCM");
        assert_eq!(v.mates[0].shield, Some(0.5));
        assert_eq!(v.mates[1].status, "STALE");
        assert_eq!(v.mates[1].age_s, 30);
        assert_eq!(v.mates[1].place, ">ArcCorp");
        f.absorb(&json!({"type": "roster_delta", "patch": {"u2": {"ship": {"hull": 0.4}}}}), false, 1_030_000);
        assert_eq!(f.view(false, 1_030_000).mates[0].hull, Some(0.4));
        assert_eq!(f.view(true, 1_030_000).mates.len(), 3);
        // The game (5.0) gives only the faces; lights are the ones Starglance holds steady.
        f.absorb(&json!({"type": "roster_delta", "patch": {"u1": {"location": {"shard": "pub_a"}}, "u2": {"location": {"shard": "pub_b", "crime_stat": 2}, "ship": {"shields": {"level": null, "faces": [1.0, 0.0, 1.0, 0.0]}, "alerts": {"hit": "major"}, "qt_fuel": 0.08, "countermeasures": {"decoy": 3}}}}}), false, 1_030_000);
        let m = &f.view(false, 1_030_000).mates[0];
        assert_eq!((m.shield, m.alarm.as_str()), (Some(0.5), "major"));
        assert_eq!(m.more, ["Under fire", "2 of 4 shield faces down", "Quantum fuel 8%", "3 decoys left", "On another server", "CrimeStat 2"]);
        let mut snap = Snapshot::empty();
        publish_view(&v, &mut snap);
        match snap.get(id::WINGB0) {
            Value::Str(s) => {
                assert_eq!(s, "Gladius|Hurston|0.90|0.50|SCM|major|Hurston");
                assert!(s.len() <= 63);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_operation_and_what_happens_in_it() {
        let mut f = Fleet::default();
        let now = 1_795_500_100_000i64;
        for m in [
            json!({"type": "hello", "me": {"id": "u1"}, "org": "Test"}),
            json!({"type": "roster", "members": {"u1": {"wing": 7}, "u2": {"handle": "Vexa", "wing": 7}, "u3": {"handle": "Far", "wing": 2}}}),
            json!({"type": "ops", "ops": [
                {"id": 8, "title": "Not mine", "state": "live", "signups": [], "objectives": []},
                {"id": 7, "title": "Cargo night", "state": "live", "phase": "forming", "starts_at": now - 100_000, "commander": "u9",
                 "wings": [{"id": 1, "name": "Escort"}], "slots": [{"id": 4, "wing": 1, "role": "Fighter pilot"}],
                 "signups": [{"member": "u1", "slot": 4, "answer": "going", "ready_at": null}], "ready_check_at": now - 5_000,
                 "objectives": [{"id": 2, "wing": 1, "text": "Meet up", "done_at": 5}, {"id": 5, "wing": 2, "text": "Load", "done_at": null}, {"id": 3, "wing": 1, "text": "Clear the route", "done_at": null}]}]}),
        ] {
            assert_eq!(f.absorb(&m, false, now), None);
        }
        let o = f.op(now).unwrap();
        assert_eq!((o.id, o.state, o.part.as_str(), o.ready, o.done), (7, 1, "Escort, Fighter pilot", 1, (1, 2)));
        assert_eq!(o.todo, Some((3, "Clear the route".into())));
        // Said when it's your wing's and just now; someone else's wing isn't, and history is only shown.
        let ev = |who: J, kind: &str, t: i64, d: J| json!({"type": "event", "member": who, "t": t, "kind": kind, "data": d});
        f.absorb(&ev(json!("u2"), "ship_lost", now - 1_000, json!({"ship": "Gladius"})), false, now);
        f.absorb(&ev(json!("u3"), "ship_lost", now - 1_000, json!({"ship": "Arrow"})), false, now);
        f.absorb(&ev(json!("u1"), "ship_lost", now - 1_000, json!({"ship": "Arrow"})), false, now);
        f.absorb(&ev(json!("u2"), "kill", now, json!({"target": "Cutlass Black"})), false, now);
        f.absorb(&ev(J::Null, "op_ready_check", now, json!({"op": {"id": 7}, "by": "Lando"})), false, now);
        f.absorb(&ev(J::Null, "op_ready_check", now, json!({"op": {"id": 8}, "by": "Lando"})), false, now);
        f.absorb(&json!({"type": "history", "events": [{"member": "u2", "t": now - 600_000, "kind": "downed", "data": {}}]}), false, now);
        assert_eq!(f.say, ["Vexa lost the Gladius.", "Ready check. Are you ready?"]);
        assert_eq!(f.feed.len(), 4);
        let mut snap = Snapshot::empty();
        publish_view(&f.view(false, now as u64), &mut snap);
        assert_eq!(snap.get(id::WING_OP), &Value::Str("1|Cargo night|Escort, Fighter pilot".into()));
        assert_eq!(snap.get(id::WING_OP_TODO), &Value::Str("1/2|Clear the route".into()));
        assert_eq!(snap.get(id::WING_OP_READY), &Value::U8(1));
    }

    #[test]
    fn hows_my_wing() {
        let r = report(&demo_view(75.0));
        assert!(r.starts_with("Vexa is in a F7C-M Super Hornet at Hurston, shields 18 percent, under fire. Ronin 77 is in a Gladius at Everus Harbor"), "{r}");
        assert!(r.ends_with("Cargo night is on. Next: See the Hercules down safely."), "{r}");
    }
}
