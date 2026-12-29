//! The Murray Cup: race and lap times from RSI's public leaderboards (Arena Commander's racing
//! modes). RSI ranks each track on its own and has no table over all of them, so "the standings"
//! are who holds which track.
//!
//! Asked for only when you ask. What's sent is the track and the season; your own place is looked
//! up in the list on this PC, so your handle isn't.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use serde_json::{json, Value as J};

const PAGE: &str = "https://robertsspaceindustries.com/en/community/leaderboards/all?mode=CR";
const API: &str = "https://robertsspaceindustries.com/api/leaderboards/getLeaderboard";
const KEEP: Duration = Duration::from_secs(1800);

pub struct Track {
    mode: &'static str,
    map: &'static str,
    pub name: &'static str,
}
const fn t(mode: &'static str, map: &'static str, name: &'static str) -> Track {
    Track { mode, map, name }
}
/// Ships' tracks (CR), then the grav races' (GR).
pub const TRACKS: [Track; 18] = [
    t("CR", "NHS-OLD-VANDERVAL", "Old Vanderval"), t("CR", "NHS-RIKKORD", "Rikkord Memorial"), t("CR", "NHS-DEFFORD-LINK", "Defford Link"), t("CR", "NHS-HALLORAN", "Halloran Circuit"),
    t("CR", "CAPLAN-CIRCUIT", "Caplan Circuit"), t("CR", "DUNLOW-DERBY", "Dunlow Derby"), t("CR", "ICEBREAKER", "Icebreaker"), t("CR", "LORVILLE-OUTSKIRTS", "Lorville Outskirts"),
    t("CR", "MINERS-LAMENT", "Miner's Lament"), t("CR", "THE-SKY-SCRAPER", "The Sky Scraper"), t("CR", "YADAR-VALLEY", "Yadar Valley"), t("CR", "PYRO-JUMP", "Pyro Jump"), t("CR", "SNAKE-PIT", "Snake Pit"),
    t("GR", "SNAKE-PIT", "Snake Pit"), t("GR", "SNAKE-PIT-REVERSE", "Snake Pit Reverse"), t("GR", "CLIO-ISLANDS", "Clio Islands"), t("GR", "SHIFTING-SANDS", "Shifting Sands"), t("GR", "RIVERS-EDGE", "River's Edge"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    /// Who holds which track; `grav`: the grav races, else the ships'.
    All { grav: bool },
    /// One track's leaders.
    Track(usize),
    /// Your own place: on one track, or wherever you have one.
    Mine(Option<usize>),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ask {
    pub what: What,
    /// Last season's.
    pub last: bool,
}

/// Your name in the game.
pub static ME: Mutex<String> = Mutex::new(String::new());

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().replace(['\u{2019}', '\''], "").chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>().split_whitespace().map(str::to_owned).collect()
}

/// The track named, however it was heard ("old Vander Val", "Ricord").
fn track_in(w: &[String], grav: bool) -> Option<usize> {
    let mut best: Option<(f32, usize, usize)> = None;
    for (i, t) in TRACKS.iter().enumerate() {
        let full = words(t.name);
        let short: Vec<String> = full.iter().filter(|x| !matches!(x.as_str(), "the" | "circuit" | "memorial" | "derby")).cloned().collect();
        let want = crate::hearing::sound(&short.concat());
        for n in 1..=(short.len() + 2).min(w.len()) {
            for s in w.windows(n) {
                let l = crate::hearing::like(&crate::hearing::sound(&s.concat()), &want);
                // A longer name beats a shorter one in it ("Snake Pit Reverse"), and the kind asked for beats the other.
                let kind = (t.mode == "GR") == grav;
                if l >= 0.78 && best.is_none_or(|b| l + if kind { 0.01 } else { 0.0 } + want.len() as f32 * 0.02 > b.0) {
                    best = Some((l + if kind { 0.01 } else { 0.0 } + want.len() as f32 * 0.02, i, n));
                }
            }
        }
    }
    best.map(|b| b.1)
}

/// Whether it's a question about the racing standings.
pub fn ask(text: &str) -> Option<Ask> {
    let w = words(text);
    let has = |l: &[&str]| w.iter().any(|x| l.contains(&x.as_str()));
    // (Other races, and shopping for a racer.)
    if w.len() > 24 || has(&["daymar", "sataball", "ship", "ships", "buy", "engine", "thruster", "song", "play", "request", "sell", "sells", "price", "route", "routes", "run", "runs"]) {
        return None;
    }
    // "Murray Cup" comes out as "Murry", "Marie", "Mary", "Moray".
    let cup = w.windows(2).any(|p| p[1] == "cup" && p[0].starts_with('m') && p[0].contains('r') && p[0].len() <= 7);
    let topic = cup || has(&["race", "races", "racing", "racer", "racers", "raceway", "speedway", "lap", "laps"]);
    let board = has(&["standing", "standings", "leaderboard", "leaderboards", "scoreboard", "leading", "leader", "leaders", "leads", "fastest", "quickest", "record", "records", "ranking", "rankings", "rank", "ranked", "winning", "results", "times"])
        || (has(&["best", "top"]) && has(&["time", "times", "lap", "racer", "racers", "pilot", "pilots"]))
        || w.windows(2).any(|p| p[0] == "first" && p[1] == "place" || p[0] == "in" && p[1] == "first");
    let grav = has(&["grav", "gravlev", "bike", "bikes", "hoverbike", "hoverbikes", "hover"]);
    let track = track_in(&w, grav);
    let plain = w.iter().any(|x| matches!(x.as_str(), "standings" | "leaderboard" | "leaderboards")) && w.len() <= 6;
    if !board || !(topic || track.is_some() || plain) {
        return None;
    }
    let last = w.windows(2).any(|p| matches!(p[0].as_str(), "last" | "previous") && matches!(p[1].as_str(), "season" | "seasons" | "patch" | "time"));
    let mine = has(&["my", "me", "i", "am"]) && !w.windows(2).any(|p| matches!(p[0].as_str(), "tell" | "give" | "show") && p[1] == "me" && !has(&["my", "i"]));
    Some(Ask { what: if mine { What::Mine(track) } else { track.map_or(What::All { grav }, What::Track) }, last })
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    name: String,
    rank: u32,
    race: Option<f32>,
    lap: Option<f32>,
}

/// "02:50.366", "01:26:58": seconds. -1 (never finished one): None.
fn secs(v: &J) -> Option<f32> {
    let s = v.as_str()?;
    let mut t = 0.0;
    for p in s.split(':') {
        t = t * 60.0 + p.parse::<f32>().ok()?;
    }
    (t > 0.0).then_some(t)
}
fn read(j: &J) -> Result<Vec<Row>> {
    if j["success"].as_i64() != Some(1) {
        return Err(anyhow!("leaderboards: {}", j["msg"].as_str().unwrap_or("no answer")));
    }
    let n = |v: &J| v.as_str().and_then(|s| s.parse().ok()).or_else(|| v.as_u64()).unwrap_or(0) as u32;
    // (An empty board has no list at all.)
    Ok(j["data"]["resultset"].as_array().map(|a| a.iter().filter_map(|r| Some(Row { name: r["nickname"].as_str()?.to_owned(), rank: n(&r["rank"]), race: secs(&r["best_race"]), lap: secs(&r["best_lap"]) })).collect()).unwrap_or_default())
}

/// A board, its first hundred, kept half an hour. `season`: its id.
type Boards = HashMap<(u32, usize), (Instant, Vec<Row>)>;
static BOARDS: Mutex<Option<Boards>> = Mutex::new(None);
/// The seasons, newest first: (id, "5.0").
static SEASONS: Mutex<Option<(Instant, Vec<(u32, String)>)>> = Mutex::new(None);

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(8)).timeout_read(Duration::from_secs(15)).build()
}

fn read_seasons(html: &str) -> Vec<(u32, String)> {
    let mut v = Vec::new();
    for part in html.split("<li class=\"js-option option").skip(1) {
        let Some(id) = part.split("rel=\"").nth(1).and_then(|r| r.split('"').next()).and_then(|r| r.parse().ok()) else { continue };
        let name = part.split('>').nth(1).and_then(|r| r.split('<').next()).unwrap_or("").trim();
        // (The page's other lists are numbers of rows and such.)
        if let Some(n) = name.strip_prefix(['V', 'v']) {
            v.push((id, n.trim().to_owned()));
        }
    }
    v
}

fn seasons() -> Result<Vec<(u32, String)>> {
    if let Some((_, v)) = SEASONS.lock().expect("seasons").as_ref().filter(|s| s.0.elapsed() < KEEP * 12) {
        return Ok(v.clone());
    }
    let v = read_seasons(&agent().get(PAGE).set("User-Agent", &crate::starmap::user_agent()).call()?.into_string()?);
    if v.is_empty() {
        return Err(anyhow!("the leaderboards list no seasons"));
    }
    *SEASONS.lock().expect("seasons") = Some((Instant::now(), v.clone()));
    Ok(v)
}

fn board(season: u32, track: usize) -> Result<Vec<Row>> {
    if let Some((_, v)) = BOARDS.lock().expect("boards").get_or_insert_with(HashMap::new).get(&(season, track)).filter(|b| b.0.elapsed() < KEEP) {
        return Ok(v.clone());
    }
    let t = &TRACKS[track];
    let q = json!({"mode": t.mode, "map": t.map, "type": "Account", "season": season.to_string(), "page": 1, "pagesize": 100});
    let v = read(&agent().post(API).set("User-Agent", &crate::starmap::user_agent()).send_json(q)?.into_json()?)?;
    BOARDS.lock().expect("boards").get_or_insert_with(HashMap::new).insert((season, track), (Instant::now(), v.clone()));
    Ok(v)
}

/// Several boards, four at a time. Those that can't be read are left out; none at all is an error.
fn boards(season: u32, tracks: &[usize]) -> Result<Vec<(usize, Vec<Row>)>> {
    let mut out = Vec::new();
    let mut why = None;
    for four in tracks.chunks(4) {
        let jobs: Vec<_> = four.iter().map(|&i| (i, std::thread::spawn(move || board(season, i)))).collect();
        for (i, j) in jobs {
            match j.join().map_err(|_| anyhow!("the lookup was lost")).and_then(|r| r) {
                Ok(v) => out.push((i, v)),
                Err(e) => why = Some(e),
            }
        }
    }
    match why {
        Some(e) if out.is_empty() => Err(e),
        _ => Ok(out),
    }
}

/// "2 minutes 50.4".
fn time_said(s: f32) -> String {
    let tenths = (s * 10.0).round() as u32;
    let (m, r) = (tenths / 600, tenths % 600);
    match m {
        0 => format!("{}.{} seconds", r / 10, r % 10),
        1 => format!("1 minute {}.{}", r / 10, r % 10),
        _ => format!("{m} minutes {}.{}", r / 10, r % 10),
    }
}
fn time_shown(s: f32) -> String {
    let ms = (s * 1000.0).round() as u32;
    format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}
fn list(v: &[String]) -> String {
    match v {
        [] => String::new(),
        [a] => a.clone(),
        [a @ .., b] => format!("{} and {b}", a.join(", ")),
    }
}
fn finished(v: &[Row]) -> Vec<&Row> {
    v.iter().filter(|r| r.race.is_some()).collect()
}

/// What to say, and the card: title, line under it, up to four rows ("left|right"), where it's from.
pub type Said = (String, (String, String, Vec<String>, String));
const ROWS: usize = 4;
const SOURCE: &str = "RSI leaderboards";

/// Who holds how many of the tracks, most first: (name, how many), and how many are held.
fn holders(b: &[(usize, Vec<Row>)]) -> (Vec<(String, usize)>, usize) {
    let mut n: Vec<(String, usize)> = Vec::new();
    let mut held = 0;
    for r in b.iter().filter_map(|(_, v)| finished(v).first().copied()) {
        held += 1;
        match n.iter_mut().find(|x| x.0 == r.name) {
            Some(x) => x.1 += 1,
            None => n.push((r.name.clone(), 1)),
        }
    }
    n.sort_by(|a, b| b.1.cmp(&a.1));
    (n, held)
}

fn say_all(name: &str, now: &[(usize, Vec<Row>)], before: Option<(&str, &[(usize, Vec<Row>)])>, grav: bool) -> Said {
    let kind = if grav { "grav race" } else { "Murray Cup" };
    let (h, held) = holders(now);
    let tops = |h: &[(String, usize)], held: usize| -> String {
        let most = h.first().map_or(0, |x| x.1);
        let first: Vec<String> = h.iter().take_while(|x| x.1 == most).map(|x| x.0.clone()).collect();
        if most < 2 || first.len() > 3 {
            return format!("the {held} tracks with a time have {} different leaders", h.len());
        }
        if first.len() == 1 && most == held {
            return format!("{} holds all {held} tracks", first[0]);
        }
        let mut s = format!("{} {} {most} of the {held} tracks{}", list(&first), if first.len() == 1 { "holds" } else { "hold" }, if first.len() == 1 { "" } else { " each" });
        if first.len() == 1 {
            if let Some(n) = h.get(1).filter(|n| n.1 > 1) {
                s += &format!(", ahead of {} with {}", n.0, n.1);
            }
        }
        s
    };
    let mut say = if held == 0 { format!("Nobody has a {kind} time on the board yet in season {name}.") } else { format!("The {kind} is ranked track by track. In season {name}, {}.", tops(&h, held)) };
    if let Some((bn, b)) = before {
        let (bh, bheld) = holders(b);
        if bheld > 0 {
            say += &format!(" It's early days: in season {bn}, {}.", tops(&bh, bheld));
        }
    }
    say += " Ask me about any track.";
    let rows = h.iter().take(ROWS).map(|(n, k)| format!("{n}|{k} track{}", if *k == 1 { "" } else { "s" }));
    (say, (if grav { "Grav race leaders" } else { "Murray Cup leaders" }.into(), format!("Season {name}"), rows.collect(), SOURCE.into()))
}

fn say_track(i: usize, name: &str, now: &[Row], before: Option<(&str, &[Row])>) -> Said {
    let t = &TRACKS[i];
    let place = format!("{}{}", t.name, if t.mode == "GR" { ", in the grav race" } else { "" });
    let f = finished(now);
    let top = |r: &Row| time_said(r.race.unwrap_or(0.0));
    let mut say = match f.as_slice() {
        [] => format!("Nobody has finished a race at {place} on the board in season {name}."),
        [a] => format!("{} leads at {place} with {}, the only time so far in season {name}.", a.name, top(a)),
        [a, b, rest @ ..] => {
            let mut s = format!("{} leads at {place} with {}, ahead of {} on {}", a.name, top(a), b.name, top(b));
            if let Some(c) = rest.first() {
                s += &format!(" and {} on {}", c.name, top(c));
            }
            s + "."
        }
    };
    if let Some((lap, who)) = f.iter().filter_map(|r| Some((r.lap?, &r.name))).min_by(|a, b| a.0.total_cmp(&b.0)) {
        // (On a track that's one long lap, the lap is the race.)
        if f.first().and_then(|r| r.race).is_some_and(|r| lap < r * 0.8) {
            say += &if f.first().is_some_and(|r| r.name == *who) { format!(" The best lap is {who}'s too, {}.", time_said(lap)) } else { format!(" The best lap is {who}'s, {}.", time_said(lap)) };
        }
    }
    if let Some((bn, r)) = before.and_then(|(n, b)| Some((n, *finished(b).first()?))) {
        say += &format!(" Season {bn} ended with {} on top, in {}.", r.name, top(r));
    }
    let rows = f.iter().take(ROWS).map(|r| format!("{}. {}|{}", r.rank, r.name, time_shown(r.race.unwrap_or(0.0)))).collect();
    (say, (t.name.into(), format!("{}, season {name}", if t.mode == "GR" { "Grav race" } else { "Murray Cup" }), rows, SOURCE.into()))
}

fn say_mine(me: &str, name: &str, b: &[(usize, Vec<Row>)], one: bool) -> Said {
    let mut v: Vec<(usize, &Row, usize)> = b.iter().filter_map(|(i, v)| v.iter().find(|r| r.name.eq_ignore_ascii_case(me)).map(|r| (*i, r, v.len()))).collect();
    v.sort_by_key(|x| (x.1.race.is_none(), x.1.rank));
    let th = |n: u32| {
        let s = match (n % 10, n % 100) { (1, x) if x != 11 => "st", (2, x) if x != 12 => "nd", (3, x) if x != 13 => "rd", _ => "th" };
        format!("{n}{s}")
    };
    let kind = |i: usize| if TRACKS[i].mode == "GR" { " in the grav race" } else { "" };
    let say = match v.first() {
        None if one => format!("You're not in the top hundred at {} in season {name}.", b.first().map_or("that track", |x| TRACKS[x.0].name)),
        None => format!("You're not in the top hundred on any track in season {name}. Go and set a time."),
        Some((i, r, _)) => match r.race {
            None => format!("You're on the board at {}{}, but with no finished race yet in season {name}.", TRACKS[*i].name, kind(*i)),
            Some(t) => {
                let mut s = format!("You're {} at {}{} in season {name}, with {}", th(r.rank), TRACKS[*i].name, kind(*i), time_said(t));
                if let Some(l) = r.lap.filter(|l| *l < t * 0.8) {
                    s += &format!(" and a best lap of {}", time_said(l));
                }
                s += ".";
                let more = v.iter().skip(1).filter(|x| x.1.race.is_some()).count();
                if more > 0 {
                    s += &format!(" That's your best place of {}{}.", more + 1, if more < 3 { ", and they're all on your panel" } else { "" });
                }
                s
            }
        },
    };
    let rows = v.iter().take(ROWS).map(|(i, r, _)| format!("{}|{}", TRACKS[*i].name, r.race.map_or("no finish yet".into(), |t| format!("{}, {}", th(r.rank), time_shown(t))))).collect();
    (say, ("Your racing times".into(), format!("Season {name}"), rows, SOURCE.into()))
}

/// Looks it up (a few seconds the first time).
pub fn answer(q: Ask, me: &str) -> Result<Said> {
    let s = seasons()?;
    let k = usize::from(q.last && s.len() > 1);
    let (id, name) = &s[k];
    // A season that has only just begun says little: the one before it comes along.
    let before = s.get(k + 1).filter(|_| !q.last);
    match q.what {
        What::All { grav } => {
            let tracks: Vec<usize> = (0..TRACKS.len()).filter(|i| (TRACKS[*i].mode == "GR") == grav).collect();
            let now = boards(*id, &tracks)?;
            let mut sizes: Vec<usize> = now.iter().map(|b| b.1.len()).collect();
            sizes.sort_unstable();
            let old = before.filter(|_| sizes.get(sizes.len() / 2).is_none_or(|n| *n < 50)).and_then(|b| Some((b.1.clone(), boards(b.0, &tracks).ok()?)));
            Ok(say_all(name, &now, old.as_ref().map(|o| (o.0.as_str(), o.1.as_slice())), grav))
        }
        What::Track(i) => {
            let now = board(*id, i)?;
            let old = before.filter(|_| now.len() < 50).and_then(|b| Some((b.1.clone(), board(b.0, i).ok()?)));
            Ok(say_track(i, name, &now, old.as_ref().map(|o| (o.0.as_str(), o.1.as_slice()))))
        }
        What::Mine(_) if me.is_empty() => Err(anyhow!("no handle")),
        What::Mine(t) => {
            let tracks = t.map_or_else(|| (0..TRACKS.len()).collect(), |i| vec![i]);
            Ok(say_mine(me, name, &boards(*id, &tracks)?, t.is_some()))
        }
    }
}

/// The answer as she says it, its card shown on the panels.
pub fn told(q: Ask, me: &str) -> String {
    match answer(q, me) {
        Ok((say, (title, sub, rows, from))) => {
            if !rows.is_empty() {
                crate::itemfinder::show_card(title, sub, rows, from);
            }
            say
        }
        Err(_) if matches!(q.what, What::Mine(_)) && me.is_empty() => "I don't know your handle yet. Get into the game and ask me again.".into(),
        Err(e) => {
            tracing::warn!("racing: {e:#}");
            "I can't reach the leaderboards right now.".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(t: &str) -> Option<(What, bool)> {
        ask(t).map(|a| (a.what, a.last))
    }
    fn tr(mode: &str, name: &str) -> usize {
        TRACKS.iter().position(|t| t.mode == mode && t.name == name).unwrap()
    }

    #[test]
    fn asked_about_racing() {
        let all = Some((What::All { grav: false }, false));
        for q in ["What are the racing standings?", "Do you know the racing standings?", "Nova, tell me the Murray Cup standings.", "who's leading the Murry Cup", "Who is winning the Marie Cup?", "Give me the race results", "What are the standings?", "Who are the top racers?", "show me the racing leaderboard"] {
            assert_eq!(a(q), all, "{q}");
        }
        assert_eq!(a("what were the racing standings last season"), Some((What::All { grav: false }, true)));
        assert_eq!(a("who's leading the grav races"), Some((What::All { grav: true }, false)));
        for (q, n) in [("Who's fastest at Old Vanderval?", "Old Vanderval"), ("who holds the record at old Vander Val", "Old Vanderval"), ("best lap at the snake pit", "Snake Pit"), ("What's the record at Miners Lament?", "Miner's Lament"), ("who's leading at the skyscraper", "The Sky Scraper"), ("fastest time at Yadar Valley", "Yadar Valley"), ("who's the fastest on Icebreaker", "Icebreaker"), ("Who leads at Ricord?", "Rikkord Memorial"), ("top time at Caplan circuit", "Caplan Circuit")] {
            assert_eq!(a(q), Some((What::Track(tr("CR", n)), false)), "{q}");
        }
        assert_eq!(a("who's fastest at snake pit reverse"), Some((What::Track(tr("GR", "Snake Pit Reverse")), false)));
        assert_eq!(a("who's fastest at the snake pit on grav bikes"), Some((What::Track(tr("GR", "Snake Pit")), false)));
        assert_eq!(a("fastest at Clio Islands"), Some((What::Track(tr("GR", "Clio Islands")), false)));
        assert_eq!(a("where do I rank in racing"), Some((What::Mine(None), false)));
        assert_eq!(a("what's my best lap at Snake Pit"), Some((What::Mine(Some(tr("CR", "Snake Pit"))), false)));
    }

    #[test]
    fn and_not_about_anything_else() {
        for q in ["tell me about the Murray Cup", "what's the best racing ship", "what's the fastest ship", "play some racing music", "what's the best trade route", "when is the Daymar Rally", "who won the war with the Vanduul", "what are the best runs", "raise the landing gear", "how fast are we going", "what time is it", "who's the leader of the Nine Tails", "where can I buy racing thrusters", "what's my reputation standing with Covalex", "top up the fuel", "set course for Lorville", "what's the best laser", "fastest way to Pyro", "what rank am I with the bounty hunters guild", "what's the best time to go mining"] {
            assert_eq!(a(q), None, "{q}");
        }
    }

    fn rows(v: &[(&str, &str, &str)]) -> Vec<Row> {
        let list: Vec<J> = v.iter().enumerate().map(|(i, r)| {
            let t = |s: &str| if s.is_empty() { json!(-1) } else { json!(s) };
            json!({"nickname": r.0, "rank": (i + 1).to_string(), "best_race": t(r.1), "best_lap": t(r.2)})
        }).collect();
        read(&json!({"success": 1, "msg": "OK", "data": {"resultset": list}})).unwrap()
    }

    #[test]
    fn what_she_says() {
        let new = rows(&[("Ann", "02:50.366", "00:55.499"), ("Bo", "03:58.700", "01:18.099"), ("Cy", "04:05.566", "00:52.966"), ("Di", "", "")]);
        let old = rows(&[("Eve", "02:28.066", "00:46.733")]);
        let (s, c) = say_track(0, "5.0", &new, Some(("4.10", &old)));
        assert_eq!(s, "Ann leads at Old Vanderval with 2 minutes 50.4, ahead of Bo on 3 minutes 58.7 and Cy on 4 minutes 5.6. The best lap is Cy's, 53.0 seconds. Season 4.10 ended with Eve on top, in 2 minutes 28.1.");
        assert_eq!(c.2, ["1. Ann|2:50.366", "2. Bo|3:58.700", "3. Cy|4:05.566"]);
        assert!(say_track(9, "5.0", &rows(&[("Ann", "", "")]), None).0.starts_with("Nobody has finished a race at The Sky Scraper"));
        let now = [(0, new.clone()), (1, old.clone()), (2, new.clone()), (3, vec![])];
        let (s, c) = say_all("5.0", &now, None, false);
        assert_eq!(s, "The Murray Cup is ranked track by track. In season 5.0, Ann holds 2 of the 3 tracks. Ask me about any track.");
        assert_eq!(c.2, ["Ann|2 tracks", "Eve|1 track"]);
        assert_eq!(say_mine("bo", "5.0", &now, false).0, "You're 2nd at Old Vanderval in season 5.0, with 3 minutes 58.7 and a best lap of 1 minute 18.1. That's your best place of 2, and they're all on your panel.");
        assert!(say_mine("Zed", "5.0", &now, false).0.starts_with("You're not in the top hundred on any track"));
        assert_eq!(say_mine("Di", "5.0", &now[..1], true).0, "You're on the board at Old Vanderval, but with no finished race yet in season 5.0.");
        // The page's list of seasons, among its other lists.
        assert_eq!(read_seasons("<li class=\"js-option option selected\" rel=\"58\" >\n V 5.0 \n</li><li class=\"js-option option \" rel=\"57\">v 4.10</li><li class=\"js-option option \" rel=\"25\">25</li>"), [(58, "5.0".to_owned()), (57, "4.10".to_owned())]);
        assert!(read(&json!({"success": 1, "data": null})).unwrap().is_empty() && read(&json!({"success": 0, "msg": "ErrBusy"})).is_err());
    }

    /// Asks RSI itself (not part of the usual run).
    #[test]
    #[ignore]
    fn live() {
        for q in ["what are the racing standings", "who's leading the grav races", "who's fastest at old vanderval", "racing standings last season", "where do I rank in racing"] {
            println!("{q}\n  {:?}\n", answer(ask(q).unwrap(), "Krotar"));
        }
    }
}
