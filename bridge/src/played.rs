//! What each radio station has just played, as heard here, and the artists you follow. The panels list
//! the songs (touch one to request it on The People's Radio, the star to follow its artist), and the
//! companion says when somebody you follow comes on. With the radio off or on another station, The
//! People's Radio is still looked at once a minute for them, while you're in the game and follow anyone.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// Rows a panel can ask for (a small one shows three).
const ROWS: usize = 8;
const KEPT: usize = 20;
/// Older than this isn't "just played".
const RECENT: i64 = 6 * 3_600_000;
/// The same artist again within this isn't told twice.
const AGAIN: i64 = 15 * 60_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Song {
    /// When it began, ms.
    at: i64,
    artist: String,
    title: String,
    /// Requested from here.
    #[serde(default)]
    asked: bool,
}

impl Song {
    fn from(line: &str, at: i64) -> Song {
        let (artist, title) = line.split_once(" - ").unwrap_or(("", line));
        Song { at, artist: artist.trim().into(), title: title.trim().into(), asked: false }
    }
}

#[derive(Default)]
struct Book {
    /// By station key: what's on now, and what was, the newest first.
    now: HashMap<String, Song>,
    past: HashMap<String, VecDeque<Song>>,
    follow: Vec<String>,
    told: HashMap<String, i64>,
    /// Goes up by one with every song added to a list: a touch on a list that has moved on still
    /// means the song that was touched.
    seq: i32,
    note: String,
    said: i32,
    say: Option<(String, Instant)>,
    asking: bool,
}

/// The name without what doesn't matter: small letters, no "the", no signs.
fn plain(s: &str) -> String {
    let w = s.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>();
    let mut v: Vec<&str> = w.split_whitespace().collect();
    if v.len() > 1 && v[0] == "the" {
        v.remove(0);
    }
    v.join(" ")
}

/// The artist without the guests: "The Prodigy feat. Pendulum" is The Prodigy.
fn main_artist(a: &str) -> &str {
    let low = a.to_ascii_lowercase();
    let cut = [" feat. ", " feat ", " ft. ", " ft ", " featuring ", " (feat", " (ft"].iter().filter_map(|x| low.find(x)).min();
    a[..cut.unwrap_or(a.len())].trim()
}

/// The names in an artist line: the whole of it, and each of several.
fn names(a: &str) -> Vec<String> {
    let mut v = vec![plain(a), plain(main_artist(a))];
    let mut s = format!(" {a} ").to_lowercase();
    for x in [" feat. ", " feat ", " ft. ", " ft ", " featuring ", " & ", " and ", " x ", " vs. ", " vs ", " with ", ",", ";", "/", "(", ")"] {
        s = s.replace(x, "\n");
    }
    v.extend(s.lines().map(plain));
    v.retain(|n| !n.is_empty());
    v
}

impl Book {
    fn follows(&self, artist: &str) -> Option<&str> {
        let all = names(artist);
        self.follow.iter().find(|f| all.contains(&plain(f))).map(String::as_str)
    }

    /// The station's title now. `on`: it's the one playing here.
    fn heard(&mut self, key: &str, station: &str, line: &str, on: bool, ms: i64) -> bool {
        let song = Song::from(line, ms);
        if self.now.get(key).is_some_and(|n| (&n.artist, &n.title) == (&song.artist, &song.title)) {
            return false;
        }
        let mut moved = false;
        if let Some(was) = self.now.insert(key.to_owned(), song.clone()) {
            let line = format!("{} - {}", was.artist, was.title);
            // Star Citizen Radio's few seconds of greetings between songs come with names like a song's.
            let greeting = key == "scr" && ms - was.at < 25_000;
            if !greeting && !was.title.is_empty() && crate::radio::is_song(&line) && !crate::radio::station_segment(&line, station) {
                let v = self.past.entry(key.to_owned()).or_default();
                v.push_front(was);
                v.truncate(KEPT);
                self.seq += 1;
                moved = true;
            }
        }
        if let Some(f) = self.follows(&song.artist).map(str::to_owned) {
            if self.told.get(&f).is_none_or(|t| ms - t > AGAIN) {
                self.told.insert(f.clone(), ms);
                let with = if song.title.is_empty() { String::new() } else { format!(", with {}", song.title) };
                self.say = Some((if on { format!("One of yours is on: {f}{with}.") } else { format!("{f} just came on {station}{with}.") }, Instant::now()));
                self.tell(if on { format!("On now: {f} - {}", song.title) } else { format!("{f} on {station}") });
            }
        }
        moved
    }

    fn tell(&mut self, note: String) {
        self.note = note;
        self.said += 1;
    }

    /// The song in that row of the list as it was at `seq`.
    fn row(&mut self, key: &str, row: usize, seq: i32) -> Option<&mut Song> {
        let moved = usize::try_from(self.seq - seq).ok().filter(|n| *n < KEPT)?;
        self.past.get_mut(key)?.get_mut(row + moved)
    }

    fn star(&mut self, artist: &str) {
        let a = main_artist(artist).to_owned();
        if a.is_empty() {
            return;
        }
        if let Some(f) = self.follows(artist).map(str::to_owned) {
            self.follow.retain(|x| *x != f);
            self.tell(format!("No longer following {f}"));
        } else {
            self.follow.push(a.clone());
            // (It's on now, or was: no need to say so.)
            self.told.insert(a.clone(), chrono::Utc::now().timestamp_millis());
            self.tell(format!("Following {a}"));
        }
    }

    fn rows(&self, key: &str, ms: i64, clock: impl Fn(i64) -> String) -> Vec<String> {
        let one = |s: &str, n: usize| {
            let s = s.replace('|', "/");
            let t = crate::wire::truncate_utf8(&s, n);
            if t.len() < s.len() { format!("{}...", crate::wire::truncate_utf8(&s, n - 3).trim_end()) } else { s }
        };
        self.past.get(key).map_or(Vec::new(), |v| {
            v.iter()
                .take(ROWS)
                .take_while(|s| ms - s.at < RECENT)
                .map(|s| {
                    let flags = u8::from(self.follows(&s.artist).is_some()) + 2 * u8::from(s.asked);
                    // 63 bytes: the time, three bars and the flags are nine, and the title leaves the artist some.
                    let artist = one(&s.artist, 54 - s.title.len().min(34));
                    let title = one(&s.title, 54 - artist.len());
                    format!("{}|{title}|{artist}|{flags}", clock(s.at))
                })
                .collect()
        })
    }
}

static BOOK: LazyLock<Mutex<Book>> = LazyLock::new(|| Mutex::new(Book::default()));
static IN_GAME: AtomicBool = AtomicBool::new(false);
static PILOT: Mutex<String> = Mutex::new(String::new());

fn book<R>(f: impl FnOnce(&mut Book) -> R) -> R {
    f(&mut BOOK.lock().expect("played"))
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    follow: Vec<String>,
    past: HashMap<String, VecDeque<Song>>,
}

fn file() -> PathBuf {
    crate::paths::data_dir().join("radio-played.json")
}

fn save() {
    let k = book(|b| Kept { follow: b.follow.clone(), past: b.past.clone() });
    if let Err(e) = serde_json::to_vec(&k).map_err(anyhow::Error::from).and_then(|v| Ok(std::fs::write(file(), v)?)) {
        tracing::warn!("radio-played.json: {e:#}");
    }
}

pub fn init() {
    let k: Kept = std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    book(|b| (b.follow, b.past) = (k.follow, k.past));
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(60));
        let listening = crate::radio::on() == Some(0);
        if listening || !IN_GAME.load(Ordering::Relaxed) || book(|b| b.follow.is_empty()) {
            continue;
        }
        if let Some(t) = crate::radio::default_now() {
            heard(crate::stations::STATIONS[0].key, &t, false);
        }
    });
}

/// A station's title, each time it changes.
pub fn heard(key: &str, title: &str, on: bool) {
    let name = crate::stations::by_key(key).map_or_else(|| crate::radio::STATION.lock().expect("radio").clone(), |s| s.name.to_owned());
    if !title.trim().is_empty() && book(|b| b.heard(key, &name, title, on, chrono::Utc::now().timestamp_millis())) {
        save();
    }
}

/// Something for the companion to say, if it's still news.
pub fn say() -> Option<String> {
    book(|b| b.say.take()).filter(|s| s.1.elapsed() < Duration::from_secs(45)).map(|s| s.0)
}

/// A touch on the radio page: "star" (the song that's on), "star_<row>_<seq>" or "ask_<row>_<seq>".
pub fn touched(op: &str) {
    let key = crate::stations::at(crate::radio::AT.load(Ordering::Relaxed) as usize);
    let at = |s: &str| s.split_once('_').and_then(|(r, q)| Some((r.parse::<usize>().ok()?, q.parse::<i32>().ok()?)));
    if op == "star" {
        star_now(None);
    } else if let Some((row, seq)) = op.strip_prefix("star_").and_then(at) {
        book(|b| {
            if let Some(a) = b.row(key, row, seq).map(|s| s.artist.clone()) {
                b.star(&a);
            }
        });
        save();
    } else if let Some((row, seq)) = op.strip_prefix("ask_").and_then(at) {
        ask(key, row, seq);
    }
}

/// Follows the artist that's on, or stops (`to`: only the one or the other). What there is to say to it.
pub fn star_now(to: Option<bool>) -> String {
    let key = crate::stations::at(crate::radio::AT.load(Ordering::Relaxed) as usize);
    let on = crate::radio::PLAYING.load(Ordering::Relaxed);
    let said = book(|b| {
        let artist = b.now.get(key).filter(|_| on).map(|s| s.artist.clone()).unwrap_or_default();
        if artist.is_empty() {
            return "I don't know who's playing.".to_owned();
        }
        if to.is_none_or(|t| t != b.follows(&artist).is_some()) {
            b.star(&artist);
        }
        match b.follows(&artist) {
            Some(f) => format!("Following {f}. I'll tell you when they come on."),
            None => format!("No longer following {}.", main_artist(&artist)),
        }
    });
    save();
    said
}

fn ask(key: &str, row: usize, seq: i32) {
    if key != crate::stations::STATIONS[0].key {
        return;
    }
    let Some(s) = book(|b| {
        if b.asking {
            return None;
        }
        let s = b.row(key, row, seq).filter(|s| !s.asked).cloned()?;
        b.asking = true;
        b.tell("Asking the station...".into());
        Some(s)
    }) else {
        return;
    };
    let user = match PILOT.lock().expect("pilot").clone() {
        p if p.is_empty() => crate::orglogo::boot(&crate::paths::data_dir()).rsi_handle,
        p => p,
    };
    std::thread::spawn(move || {
        let (ok, note) = crate::radio::ask_for(&s.artist, &s.title, &user);
        book(|b| {
            b.asking = false;
            b.tell(note);
            if let Some(x) = b.past.values_mut().flatten().find(|x| x.at == s.at && x.title == s.title).filter(|_| ok) {
                x.asked = true;
            }
        });
        save();
    });
}

pub fn artists() -> Vec<String> {
    book(|b| b.follow.clone())
}

pub fn set_artists(list: &[String]) {
    book(|b| {
        b.follow.clear();
        for a in list.iter().map(|a| a.trim()).filter(|a| !plain(a).is_empty()).take(100) {
            if !b.follow.iter().any(|f| plain(f) == plain(a)) {
                b.follow.push(a.chars().take(60).collect());
            }
        }
    });
    save();
}

pub fn publish(at: u8, on: bool, snap: &mut crate::snapshot::Snapshot) {
    use crate::fields_gen::id;
    use crate::wire::Value;
    let pilot = match snap.get(id::PLAYER) { Value::Str(p) if !p.is_empty() => Some(p), _ => None };
    IN_GAME.store(pilot.is_some(), Ordering::Relaxed);
    if let Some(p) = pilot {
        p.clone_into(&mut PILOT.lock().expect("pilot"));
    }
    let key = crate::stations::at(at as usize);
    book(|b| {
        let rows = b.rows(key, chrono::Utc::now().timestamp_millis(), |t| chrono::DateTime::from_timestamp_millis(t).map_or(String::new(), |d| d.with_timezone(&chrono::Local).format("%H:%M").to_string()));
        for i in 0..ROWS {
            snap.put(id::RADIO_PLAYED_0 + i as u16, rows.get(i).map_or(Value::Absent, |r| Value::Str(r.clone())));
        }
        let artist = b.now.get(key).filter(|_| on).map_or("", |s| &s.artist);
        snap.put(id::RADIO_FAV, Value::U8(if artist.is_empty() { 0 } else { 1 + u8::from(b.follows(artist).is_some()) }));
        snap.put(id::RADIO_PLAYED_SEQ, Value::I32(b.seq));
        snap.put(id::RADIO_NOTE, Value::Str(crate::wire::truncate_utf8(&b.note, 63).to_owned()));
        snap.put(id::RADIO_SAID, Value::I32(b.said));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_songs_before_this_one() {
        let mut b = Book::default();
        let min = 60_000;
        let tpr = "The People's Radio";
        for (i, t) in ["The Prodigy - Breathe", "The Prodigy - Breathe", "Orbital - Halcyon + On + On", "The People's Radio - SpaceWeather", "TPR - Station ID", "Kosheen - Hide U", "Goldie - Inner City Life"].iter().enumerate() {
            b.heard("tpr", tpr, t, true, i as i64 * min);
        }
        b.heard("hcn1", "HCN Radio One", "ABBA - Waterloo", true, 0);
        let clock = |t: i64| format!("14:{:02}", t / min);
        // Newest first, without the one that's on, the station's own spots, or another station's.
        assert_eq!(b.rows("tpr", 10 * min, clock), ["14:05|Hide U|Kosheen|0", "14:02|Halcyon + On + On|Orbital|0", "14:00|Breathe|The Prodigy|0"]);
        assert!(b.rows("hcn1", 10 * min, clock).is_empty() && b.rows("tpr", 7 * 3_600_000, clock).is_empty());
        // Touched just as the list moved on: still the song that was touched.
        let seq = b.seq;
        b.heard("tpr", tpr, "Adam F - Circles", true, 8 * min);
        assert_eq!(b.row("tpr", 0, seq).unwrap().title, "Hide U");
        assert_eq!(b.row("tpr", 0, seq + 1).unwrap().title, "Inner City Life");
        assert!(b.row("tpr", 9, seq).is_none() && b.row("tpr", 0, seq + 9).is_none());
        // Whatever the names, a row fits a field and says when it's cut.
        for (a, t) in [("A".repeat(80), "T".repeat(80)), ("é".repeat(60), "x|y".into()), ("Me".into(), "ü".repeat(70)), (String::new(), "Z".repeat(90))] {
            b.past.insert("x".into(), [Song { at: 0, artist: a, title: t, asked: true }].into());
            let r = b.rows("x", min, clock).remove(0);
            assert!(r.len() <= 63 && r.matches('|').count() == 3 && r.ends_with("|2") && (r.contains("...") || r.contains("x/y")), "{r}");
        }
    }

    #[test]
    fn who_you_follow() {
        let mut b = Book::default();
        b.star("The Prodigy feat. Pendulum");
        assert_eq!((b.follow.clone(), b.note.as_str(), b.said), (vec!["The Prodigy".to_owned()], "Following The Prodigy", 1));
        for a in ["Prodigy", "THE PRODIGY", "Orbital & The Prodigy", "Pendulum, The Prodigy", "Public Enemy vs. The Prodigy"] {
            assert!(b.follows(a).is_some(), "{a}");
        }
        for a in ["Prodigy of Mobb Deep", "", "The The", "Orbital"] {
            assert!(b.follows(a).is_none(), "{a}");
        }
        b.follow.push("Above & Beyond".into());
        assert!(b.follows("Above & Beyond").is_some() && b.follows("Beyond").is_none());
        // Starred just now: not told again at once. Later: yes, and not for every song in a row.
        let t0 = chrono::Utc::now().timestamp_millis() + AGAIN + 1000;
        let tpr = "The People's Radio";
        b.say = None;
        b.heard("tpr", tpr, "The Prodigy - Omen", false, t0);
        assert_eq!(b.say.take().unwrap().0, "The Prodigy just came on The People's Radio, with Omen.");
        assert_eq!(b.note, "The Prodigy on The People's Radio");
        b.heard("tpr", tpr, "The Prodigy - Poison", true, t0 + 60_000);
        assert!(b.say.is_none());
        b.heard("tpr", tpr, "Above & Beyond - Sun & Moon", true, t0 + 120_000);
        assert_eq!(b.say.take().unwrap().0, "One of yours is on: Above & Beyond, with Sun & Moon.");
        // Again: no longer.
        b.star("Prodigy");
        assert_eq!((b.follow.len(), b.note.as_str()), (1, "No longer following The Prodigy"));
        // A line that's no artist and title can't be followed.
        b.star("");
        assert_eq!(b.follow.len(), 1);
    }
}
