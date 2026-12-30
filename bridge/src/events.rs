//! What's on in the 'verse: the yearly events, with their dates when RSI has announced them and
//! their usual time of year when it hasn't. The list is `data/events.json` in StarScreen's
//! repository: built in, and read again from GitHub once a day.

use std::path::PathBuf;
use std::sync::Mutex;

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};

use crate::fields_gen::id;
use crate::snapshot::Snapshot;
use crate::wire::Value;

const BUILT_IN: &str = include_str!("../../data/events.json");
const URL: &str = "https://raw.githubusercontent.com/jade-on-mesh/StarScreen/main/data/events.json";

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Yearly {
    key: String,
    name: String,
    /// Other names for it.
    say: Vec<String>,
    /// "MM-DD".
    start: String,
    by_year: std::collections::BTreeMap<String, String>,
    days: i64,
    about: String,
    /// Announced: from and until, UTC.
    dates: Vec<(String, String)>,
}

impl Yearly {
    fn announced(&self) -> Vec<(DateTime<Utc>, DateTime<Utc>)> {
        self.dates.iter().filter_map(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).collect()
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct File {
    checked: String,
    events: Vec<Yearly>,
}

/// One time it's held.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct On {
    pub key: String,
    pub name: String,
    pub about: String,
    pub from: i64,
    pub to: i64,
    /// Announced, not only its usual time.
    pub sure: bool,
}

static FILE: Mutex<Option<File>> = Mutex::new(None);

fn read(text: &str) -> Option<File> {
    serde_json::from_str::<File>(text).ok().filter(|f| !f.events.is_empty())
}

fn file<R>(f: impl FnOnce(&File) -> R) -> R {
    let mut g = FILE.lock().expect("events");
    f(g.get_or_insert_with(|| read(BUILT_IN).unwrap_or_default()))
}

pub fn start(dir: PathBuf) {
    // The newer of the two: what was read before, and what came with this version.
    let keep = dir.join("events.json");
    let take = |text: &str| {
        let Some(new) = read(text) else { return false };
        let newer = file(|f| new.checked >= f.checked);
        if newer {
            *FILE.lock().expect("events") = Some(new);
        }
        newer
    };
    if let Ok(t) = std::fs::read_to_string(&keep) {
        take(&t);
    }
    std::thread::spawn(move || loop {
        match ureq::get(URL).timeout(std::time::Duration::from_secs(20)).set("User-Agent", &crate::starmap::user_agent()).call().map_err(|e| e.to_string()).and_then(|r| r.into_string().map_err(|e| e.to_string())) {
            Ok(t) => {
                if take(&t) {
                    let _ = std::fs::write(&keep, &t);
                }
            }
            Err(e) => tracing::info!("event dates: {e}"),
        }
        std::thread::sleep(std::time::Duration::from_secs(86_400));
    });
}

fn day(y: i32, md: &str) -> Option<DateTime<Utc>> {
    let (m, d) = md.split_once('-')?;
    Some(NaiveDate::from_ymd_opt(y, m.parse().ok()?, d.parse().ok()?)?.and_hms_opt(16, 0, 0)?.and_utc())
}

/// Every time it's held in the years given: as announced, else its usual time.
fn times(e: &Yearly, years: std::ops::RangeInclusive<i32>) -> Vec<(DateTime<Utc>, DateTime<Utc>, bool)> {
    let dates = e.announced();
    let mut all: Vec<_> = dates.iter().map(|(a, b)| (*a, *b, true)).collect();
    for y in years {
        let Some(a) = day(y, e.by_year.get(&y.to_string()).unwrap_or(&e.start)) else { continue };
        // (Announced for that year: its usual time says nothing more.)
        if dates.iter().any(|(s, _)| (*s - a).num_days().abs() < 90) {
            continue;
        }
        all.push((a, a + Duration::days(e.days.max(1)), false));
    }
    all.sort_by_key(|o| o.0);
    all
}

/// Days since 1 January 2020, as the panels' calendar counts.
fn day_no(t: DateTime<Utc>) -> i64 {
    (t.date_naive() - NaiveDate::from_ymd_opt(2020, 1, 1).expect("date")).num_days()
}

/// The panels' calendar: today, and each event with its times within about a year either way.
fn calendar(f: &File, now: DateTime<Utc>) -> Vec<(u16, Value)> {
    let mut v = vec![(id::CAL_TODAY, Value::I32(day_no(now) as i32))];
    let str = |s: &str| if s.is_empty() { Value::Absent } else { Value::Str(crate::wire::truncate_utf8(s, 63).to_owned()) };
    for i in 0..12u16 {
        let e = f.events.get(usize::from(i));
        let line = e.map(|e| {
            let mut s = format!("{}|", crate::wire::truncate_utf8(&e.name, 34));
            let near = times(e, now.year() - 2..=now.year() + 2).into_iter().map(|(a, b, sure)| {
                // Its usual time runs `days` days; announced, to the day it ends.
                let n = if sure { day_no(b) - day_no(a) + 1 } else { e.days.max(1) };
                (day_no(a), n.clamp(1, 99), sure)
            });
            for (a, n, sure) in near.filter(|(a, n, _)| (a - day_no(now)).abs() < 400 || (a + n - day_no(now)).abs() < 400).take(4) {
                s.push_str(&format!("{a:04}{n:02}{}", u8::from(sure)));
            }
            s
        });
        v.push((id::CAL_EV_0 + i, str(&line.unwrap_or_default())));
        // What it's about, over two fields, cut between words.
        let about = e.map_or("", |e| e.about.as_str());
        let cut = if about.len() <= 63 { about.len() } else { crate::wire::truncate_utf8(about, 63).rfind(' ').map_or(63, |n| n + 1) };
        v.push((id::CAL_ABOUT_0 + i * 2, str(&about[..cut])));
        v.push((id::CAL_ABOUT_0 + i * 2 + 1, str(&about[cut..])));
    }
    v
}

/// Each event's next time (or the one that's on), the soonest first.
fn coming(f: &File, now: DateTime<Utc>) -> Vec<On> {
    let mut v: Vec<On> = Vec::new();
    for e in &f.events {
        let on = |a: DateTime<Utc>, b: DateTime<Utc>, sure| On { key: e.key.clone(), name: e.name.clone(), about: e.about.clone(), from: a.timestamp_millis(), to: b.timestamp_millis(), sure };
        let mut all: Vec<On> = times(e, now.year() - 1..=now.year() + 1).into_iter().map(|(a, b, sure)| on(a, b, sure)).collect();
        all.retain(|o| o.to > now.timestamp_millis());
        // One that's on by its usual time only isn't known to be on.
        all.retain(|o| o.sure || o.from > now.timestamp_millis());
        v.extend(all.into_iter().take(2));
    }
    v.sort_by_key(|o| (o.from, o.to));
    // The next of each, and the one after when the first is on now.
    let t = now.timestamp_millis();
    let mut seen = std::collections::HashSet::new();
    v.retain(|o| o.from <= t || seen.insert(o.key.clone()));
    v
}

fn local(ms: i64) -> DateTime<chrono::Local> {
    use chrono::TimeZone;
    chrono::Local.timestamp_millis_opt(ms).single().unwrap_or_default()
}

/// "in 5 days", "tomorrow", "in about 6 weeks".
fn until(ms: i64, sure: bool) -> String {
    let h = ms / 3_600_000;
    let d = (h + 12) / 24;
    match (sure, h, d) {
        (true, 0..=1, _) => "within the hour".into(),
        (true, 2..=23, _) => format!("in {h} hours"),
        (true, _, 0..=1) => "in a day".into(),
        (true, _, 2..=20) => format!("in {d} days"),
        (false, _, 0..=10) => "in a week or so".into(),
        (_, _, 0..=75) => format!("in about {} weeks", (d + 3) / 7),
        _ => format!("in about {} months", (d + 15) / 30),
    }
}

pub fn publish(snap: &mut Snapshot) {
    type Out = (std::time::Instant, Value, Value, Vec<(u16, Value)>);
    static OUT: Mutex<Option<Out>> = Mutex::new(None);
    let mut g = OUT.lock().expect("events out");
    if g.as_ref().is_none_or(|o| o.0.elapsed().as_secs() >= 60) {
        let now = Utc::now();
        let (v, cal) = file(|f| (coming(f, now), calendar(f, now)));
        let t = now.timestamp_millis();
        let row = |o: Option<&On>, to: bool| o.map_or(Value::Absent, |o| {
            let at = if to { o.to } else { o.from };
            Value::Str(crate::wire::truncate_utf8(&format!("{}|{}|{}|{}", o.name, until(at - t, o.sure), local(at).format("%-d %b"), u8::from(o.sure)), 63).to_owned())
        });
        *g = Some((std::time::Instant::now(), row(v.iter().find(|o| o.from <= t), true), row(v.iter().find(|o| o.from > t), false), cal));
    }
    if let Some((_, a, b, cal)) = g.as_ref() {
        for (f, v) in cal {
            snap.put(*f, v.clone());
        }
        snap.put(id::EVENT_NOW, a.clone());
        snap.put(id::EVENT_NEXT, b.clone());
    }
}

pub fn report() -> J {
    let now = Utc::now();
    let t = now.timestamp_millis();
    let (v, checked) = file(|f| (coming(f, now), f.checked.clone()));
    json!({"checked": checked, "now": t, "events": v.iter().map(|o| json!({"key": o.key, "name": o.name, "about": o.about, "from": o.from, "to": o.to, "sure": o.sure, "on": o.from <= t, "when": until(if o.from <= t { o.to } else { o.from } - t, o.sure)})).collect::<Vec<_>>()})
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    /// What's on and what's next.
    What,
    /// When one is, by its key.
    When(&'static str),
}

pub fn ask(t: &str) -> Option<Ask> {
    if [
        "what events are on", "what events are going on", "are there any events", "are there any events on", "any events on", "any events coming up", "what events are coming up", "what's the next event", "what is the next event", "when's the next event", "when is the next event",
        "what's on in the verse", "what's on in the 'verse", "what's going on in the verse", "what's going on in the 'verse", "what's coming up", "what festivals are on", "is there an event on", "is there a festival on", "what's the next festival", "when's the next festival", "event calendar",
    ]
    .contains(&t)
    {
        return Some(Ask::What);
    }
    let r = ["when is ", "when's ", "when does ", "how long until ", "how long till ", "how long is ", "is ", "what day is "].iter().find_map(|l| t.strip_prefix(l))?;
    let r = [" start", " begin", " end", " on", " over", " this year", " next year"].iter().fold(r.trim_start_matches("the "), |r, x| r.strip_suffix(x).unwrap_or(r));
    file(|f| f.events.iter().find(|e| e.name.to_lowercase() == r || e.say.iter().any(|s| s.trim_start_matches("the ") == r)).map(|e| e.key.clone())).map(|k| Ask::When(Box::leak(k.into_boxed_str())))
}

/// The events on now, for the briefing; empty when there are none.
pub fn on_now() -> String {
    file(|f| on_said(f, Utc::now()))
}

fn on_said(f: &File, now: DateTime<Utc>) -> String {
    let v = coming(f, now);
    let day = |ms: i64| { let d = local(ms); format!("{} {}", d.format("%B"), d.day()) };
    v.iter().filter(|o| o.from <= now.timestamp_millis()).map(|o| format!("{} is on until {}.", o.name, day(o.to))).collect::<Vec<_>>().join(" ")
}

pub fn answer(a: Ask) -> String {
    file(|f| said(f, a, Utc::now()))
}

fn said(f: &File, a: Ask, now: DateTime<Utc>) -> String {
    let t = now.timestamp_millis();
    let v = coming(f, now);
    let date = |ms: i64| { let d = local(ms); format!("{} {}", d.format("%B"), d.day()) };
    let one = |o: &On| {
        if o.from <= t {
            format!("{} is on until {}.", o.name, date(o.to))
        } else if o.sure {
            format!("{} starts on {}, {}.", o.name, date(o.from), until(o.from - t, true))
        } else {
            format!("{} is usually around {}, {}. Its dates aren't out yet.", o.name, date(o.from), until(o.from - t, false))
        }
    };
    match a {
        Ask::When(k) => v.iter().find(|o| o.key == k).map(|o| format!("{} {}", one(o), o.about)).unwrap_or_else(|| "I don't have a date for that.".into()),
        Ask::What => {
            let on: Vec<String> = v.iter().filter(|o| o.from <= t).map(one).collect();
            let next = v.iter().find(|o| o.from > t).map(one).unwrap_or_default();
            format!("{} {next}", if on.is_empty() { "Nothing's on that I know of.".to_owned() } else { on.join(" ") }).trim().to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whats_on_and_whats_next() {
        let f = read(BUILT_IN).expect("data/events.json");
        assert!(f.events.len() == 11 && f.events.iter().all(|e| e.announced().len() == e.dates.len() && day(2027, &e.start).is_some()));
        let at = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        let v = coming(&f, at("2026-12-28T12:00:00Z"));
        assert!(v[0].name == "Luminalia" && v[0].sure);
        assert_eq!((v[1].name.as_str(), v[1].sure), ("Red Festival", false));
        assert!(said(&f, Ask::What, at("2026-12-28T12:00:00Z")).starts_with("Luminalia is on until January 11. Red Festival is usually around February 6, in about 6 weeks."), "{}", said(&f, Ask::What, at("2026-12-28T12:00:00Z")));
        assert_eq!(on_said(&f, at("2026-12-28T12:00:00Z")), "Luminalia is on until January 11.");
        assert_eq!(on_said(&f, at("2027-05-20T12:00:00Z")), "");
        // Its usual days alone don't mean it's on.
        let v = coming(&f, at("2027-05-20T12:00:00Z"));
        assert_eq!((v[0].name.as_str(), v[0].sure), ("Alien Week", false));
        assert!(said(&f, Ask::What, at("2027-05-20T12:00:00Z")).starts_with("Nothing's on that I know of."));
    }

    #[test]
    fn the_panels_calendar() {
        let f = read(BUILT_IN).expect("data/events.json");
        assert!(f.events.len() <= 12);
        for now in ["2026-12-29T05:00:00Z", "2027-07-01T00:00:00Z"] {
            let v = calendar(&f, now.parse().unwrap());
            let get = |id: u16| v.iter().find(|x| x.0 == id).map(|x| x.1.clone());
            for (i, e) in f.events.iter().enumerate() {
                let Some(Value::Str(s)) = get(id::CAL_EV_0 + i as u16) else { panic!() };
                let (name, t) = s.split_once('|').unwrap();
                assert!(name == e.name && t.len() % 7 == 0 && t.len() >= 14 && s.len() <= 63, "{s}");
                let part = |k| match get(id::CAL_ABOUT_0 + i as u16 * 2 + k) { Some(Value::Str(s)) => s, _ => String::new() };
                assert_eq!(part(0) + &part(1), e.about);
            }
        }
        let v = calendar(&f, "2026-12-29T05:00:00Z".parse().unwrap());
        assert_eq!(v[0].1, Value::I32(2554));
        // Luminalia, 10 December to 11 January, announced; Red Festival 6 to 19 February, usual.
        let has = |n: &str, t: &str| v.iter().any(|x| matches!(&x.1, Value::Str(s) if s.starts_with(n) && s.split_once('|').unwrap().1.as_bytes().chunks(7).any(|c| c == t.as_bytes())));
        assert!(has("Luminalia", "2535331") && has("Red Festival", "2593140"));
    }

    #[test]
    fn asked_by_name() {
        assert_eq!(ask("when is invictus"), Some(Ask::When("invictus")));
        assert_eq!(ask("when does the red festival start"), Some(Ask::When("red")));
        assert_eq!(ask("how long until luminalia"), Some(Ask::When("luminalia")));
        assert_eq!(ask("what events are on"), Some(Ask::What));
        assert_eq!(ask("when is the next sunrise"), None);
        assert_eq!(ask("is the gear down"), None);
    }
}
