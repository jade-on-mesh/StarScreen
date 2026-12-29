//! Telling The People's Radio you've landed at Levski, or who a song is for, so a host can say so
//! on air. Off until you switch it on (Options › Radio); while it's off nothing is sent.
//!
//! What goes to the station is your pilot name (as with a song request) and either the word
//! "landed" or the crew name you gave: never your ship, your server or anything about your account.
//!
//! The landing is read from the game's own log, not from telemetry, which the Star Citizen Developer
//! Terms keep on this PC: the log says when you come into Levski's landing zone and when you leave a
//! pilot's seat. It says nothing of a passenger's seat, so someone else's flight counts from the first
//! thing you do there that takes your own feet: buying at a counter, or calling a ship at a terminal.

use std::path::Path;

use anyhow::Result;

use crate::gamelog::LogEvent;
use crate::radio::{Outcome, Settings};

const URL: &str = "https://thepeoplesradio.space/peoples_embed/StationOps/novahail.php";

// ---- Landing at Levski ---------------------------------------------------------------------------

/// The number the game's log gives Levski's landing zone.
const LEVSKI: u64 = 3_723_364_946;
/// A log line older than this is history, not something happening now.
const FRESH_MS: i64 = 2 * 60_000;
/// Out of the zone for less than this (it flickers as you pass through the hangar doors): you never left.
const AWAY_MS: i64 = 2 * 60_000;
/// The game moves you about for a moment after you spawn.
const SPAWN_MS: i64 = 60_000;
/// Out of the seat this long and still there: you landed. (Losing the ship empties the seat too.)
const SETTLE_MS: i64 = 30_000;
const LATEST_MS: i64 = 5 * 60_000;
/// A passenger's first errand this long after coming in isn't an arrival any more.
const ERRAND_MS: i64 = 30 * 60_000;

/// What's known of being in one landing zone.
#[derive(Clone, Copy, Default)]
struct Stay {
    /// You flew into it, and haven't been announced there.
    flew: bool,
    came: i64,
    /// When you left the pilot's seat there.
    seat: i64,
    /// You did something there on foot.
    afoot: bool,
}

/// Notices you arriving at Levski: once each time you fly in and get out.
#[derive(Default)]
pub struct Arrivals {
    /// The landing zone you're in (0: none).
    here: u64,
    stay: Stay,
    spawned: i64,
    /// The zone before this one: which, when you left it, and how it was there.
    before: Option<(u64, i64, Stay)>,
    /// Levski's number, if a game update has changed it.
    learned: u64,
}

impl Arrivals {
    fn levski(&self) -> bool {
        self.here != 0 && (self.here == LEVSKI || self.here == self.learned)
    }

    pub fn hear(&mut self, e: &LogEvent, me: &str, now: i64) {
        let mine = |n: &str| !me.is_empty() && n.eq_ignore_ascii_case(me);
        let live = |ms: i64| (now - ms).abs() < FRESH_MS;
        match e {
            LogEvent::InvHere { utc_ms, landing, spawned, .. } => {
                let ms = *utc_ms;
                if *spawned || !live(ms) {
                    let s = if *spawned { ms } else { self.spawned };
                    *self = Arrivals { here: *landing, spawned: s, learned: self.learned, ..Default::default() };
                    return;
                }
                if *landing == self.here {
                    return;
                }
                let back = self.before.filter(|b| b.0 == *landing && ms - b.1 < AWAY_MS);
                self.before = Some((self.here, ms, self.stay));
                self.here = *landing;
                self.stay = back.map_or(Stay { flew: ms - self.spawned >= SPAWN_MS, came: ms, ..Default::default() }, |b| b.2);
            }
            LogEvent::InvName { name, .. } if name == "Nyx_Levski" => self.learned = self.here,
            LogEvent::LeftSeat { utc_ms } if live(*utc_ms) => self.stay.seat = *utc_ms,
            LogEvent::ShopBuy { utc_ms, .. } | LogEvent::Commodity { utc_ms, .. } | LogEvent::Claim { utc_ms, sent: true, .. } | LogEvent::ShipCalled { utc_ms }
                if live(*utc_ms) && (0..ERRAND_MS).contains(&(utc_ms - self.stay.came)) => self.stay.afoot = true,
            LogEvent::JoinPu { .. } | LogEvent::Disconnected { .. } | LogEvent::FatalCollision { pilot: true, .. } => self.lost(),
            LogEvent::ActorDead { actor, .. } if mine(actor) => self.lost(),
            LogEvent::ActorDeath { victim, .. } if mine(victim) => self.lost(),
            _ => {}
        }
    }

    fn lost(&mut self) {
        (self.stay, self.before) = (Stay::default(), None);
    }

    /// True once, when you've landed.
    pub fn tick(&mut self, now: i64) -> bool {
        let s = self.stay;
        let yes = self.levski() && s.flew && (s.afoot || s.seat > 0 && (SETTLE_MS..LATEST_MS).contains(&(now - s.seat)));
        if yes {
            self.stay.flew = false;
        }
        yes
    }
}

/// You've landed: the station hears of it once, if you've switched that on. Never tried again.
pub fn landed(data_dir: &Path, user: &str) {
    let s = crate::radio::load(data_dir);
    let user = user.to_owned();
    if !s.hail {
        return;
    }
    std::thread::spawn(move || land(&s, &user, post));
}

fn land(s: &Settings, user: &str, mut post: impl FnMut(&[(&str, &str)]) -> Result<(u16, String)>) {
    if !s.hail || user.trim().is_empty() {
        return;
    }
    match post(&[("kind", "landed"), ("username", &crate::radio::user_name(user))]) {
        Ok((code, body)) => tracing::info!("radio: told The People's Radio you've landed ({code}: {})", short(&body)),
        Err(e) => tracing::info!("radio: couldn't tell The People's Radio you've landed ({e:#})"),
    }
}

// ---- Who a song is for ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Who {
    /// "for my crew": the name in the radio's settings.
    Mine,
    Named(String),
}

/// What became of a dedication.
#[derive(Clone, Debug, PartialEq)]
pub enum Told {
    Heard(String),
    Missed(String),
    /// It's switched off.
    Off,
    /// "My crew" has no name yet.
    NoName,
}

impl Told {
    pub fn line(&self) -> String {
        match self {
            Told::Heard(c) => format!("The station knows it's for {c}."),
            Told::Missed(c) => format!("The dedication to {c} didn't go through, though."),
            Told::Off => "The station wasn't told who it's for: that's switched off in the radio settings.".into(),
            Told::NoName => "The station wasn't told who it's for: your crew has no name in the radio settings.".into(),
        }
    }
}

/// Letters, digits, spaces, - and _, at most 30 of them.
pub fn clean_crew(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_') { c } else if c == '\'' || c == '’' { '\0' } else { ' ' }).filter(|c| *c != '\0').collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    t.chars().take(30).collect::<String>().trim().to_owned()
}

/// "team exile" → "Team Exile" (speech comes in small letters); a name with capitals stays as it is.
fn capitals(s: &str) -> String {
    if s.chars().any(char::is_uppercase) {
        return s.to_owned();
    }
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The crew's name in an answer to "what's your crew called?".
pub fn crew_answer(text: &str) -> String {
    let mut t = clean_crew_long(text);
    loop {
        let low = t.to_lowercase();
        let cut = (low.len() == t.len())
            .then(|| ["were called ", "we are called ", "were ", "we are ", "its called ", "it is called ", "its ", "it is ", "theyre called ", "theyre ", "they are ", "my crew is called ", "my crew is ", "our crew is ", "the crew is ", "the name is ", "call us ", "call them ", "called ", "um ", "uh ", "crew "].iter().find(|l| low.starts_with(**l)))
            .flatten();
        match cut {
            Some(l) => t = t[l.len()..].to_owned(),
            None => return capitals(&clean_crew(&t)),
        }
    }
}

fn clean_crew_long(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, '\'' | '’')).map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_') { c } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

const ON_RADIO: [&str; 10] = [
    " on the people's radio", " on the peoples radio", " on people's radio", " from the people's radio", " to the people's radio", " on the radio", " from the radio", " on the station", " on tpr", " please",
];

/// "andromedik for my crew" → "andromedik" and who it's for. A song's own title keeps its "for"
/// ("music for airports"): only a team, a crew or a squad counts, or "for crew" and any name.
pub fn split(t: &str) -> (String, Option<Who>) {
    // (Said before the radio: "play it for my crew on the people's radio".)
    let tail = ON_RADIO.iter().find(|x| t.ends_with(**x)).copied().unwrap_or("");
    let core = &t[..t.len() - tail.len()];
    let none = || (t.to_owned(), None);
    let Some(at) = core.rfind(" for ") else { return none() };
    let (song, who) = (core[..at].trim(), core[at + 5..].trim());
    // ("Play something for my crew" names no song.)
    if song.is_empty() || who.is_empty() {
        return none();
    }
    let who = who.strip_prefix("the crew of ").unwrap_or(who);
    let w: Vec<&str> = who.split(' ').collect();
    const GROUP: [&str; 9] = ["crew", "team", "squad", "squadron", "org", "gang", "crewmates", "wing", "fleet"];
    let who = if w.len() == 2 && matches!(w[0], "my" | "our" | "the") && GROUP.contains(&w[1]) {
        Who::Mine
    } else if core[at + 5..].trim().starts_with("the crew of ") {
        Who::Named(who.to_owned())
    } else if w.len() > 1 && w.len() < 7 && w[0] == "crew" {
        Who::Named(w[1..].join(" "))
    } else if w.len() > 1 && w.len() < 7 && !matches!(w[0], "my" | "our" | "a" | "your") && (matches!(w[0], "team" | "squad" | "squadron") || matches!(w[w.len() - 1], "crew" | "team" | "squad" | "squadron")) {
        Who::Named(who.strip_prefix("the ").unwrap_or(who).to_owned())
    } else {
        return none();
    };
    (format!("{song}{tail}"), Some(who))
}

/// The song and who it's for as one request ("song request <this>"), which `split` takes apart again.
pub fn join(song: &str, who: Option<&Who>) -> String {
    match who {
        None => song.to_owned(),
        Some(Who::Mine) => format!("{song} for my crew"),
        Some(Who::Named(n)) => format!("{song} for crew {n}"),
    }
}

/// Sends a request: first who it's for, if you said, then the song, whatever became of the first.
pub fn request(s: &Settings, song: &str, who: Option<&Who>, user: &str) -> (Outcome, Option<Told>) {
    request_with(s, song, who, user, post, |song, user| {
        crate::radio::request_outcome(song, user).unwrap_or_else(|e| Outcome { queued: false, asked: song.to_owned(), song: song.to_owned(), reply: format!("{e:#}") })
    })
}

fn request_with(s: &Settings, song: &str, who: Option<&Who>, user: &str, mut post: impl FnMut(&[(&str, &str)]) -> Result<(u16, String)>, mut ask: impl FnMut(&str, &str) -> Outcome) -> (Outcome, Option<Told>) {
    let told = who.map(|w| {
        if !s.hail {
            return Told::Off;
        }
        let crew = match w {
            Who::Mine => clean_crew(&s.crew),
            Who::Named(n) if clean_crew(n).eq_ignore_ascii_case(&clean_crew(&s.crew)) => clean_crew(&s.crew),
            Who::Named(n) => capitals(&clean_crew(n)),
        };
        if crew.is_empty() {
            return Told::NoName;
        }
        let r = post(&[("kind", "crew"), ("username", &crate::radio::user_name(user)), ("crew", &crew)]);
        match &r {
            Ok((code, body)) => tracing::info!("radio: told the station the song is for {crew} ({code}: {})", short(body)),
            Err(e) => tracing::info!("radio: couldn't tell the station the song is for {crew} ({e:#})"),
        }
        if r.is_ok_and(|(code, body)| code == 200 && body.trim() == "The station heard you.") { Told::Heard(crew) } else { Told::Missed(crew) }
    });
    (ask(song, user), told)
}

fn short(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect()
}

/// One call to the station, sent once.
fn post(form: &[(&str, &str)]) -> Result<(u16, String)> {
    crate::radio::station_form(URL, form)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gamelog::parse_line;

    /// The lines of a real landing at Levski (22 to 23 December), with everyone's numbers taken out.
    fn here(at: &str, a: u64, b: u64, c: u64, d: u64) -> String {
        format!("<2026-12-23T{at}Z> [Notice] <Update Inventory Location> Player [Jade] is changing location. Landing [{a}] -> [{b}]. Location [{c}] -> [{d}]. Pending [0] [Team_CoreGameplayFeatures][Inventory]")
    }
    fn seat(at: &str) -> String {
        format!("<2026-12-23T{at}Z> [Notice] <Vehicle Control Flow> CVehicleMovementBase::ClearDriver: Local client node [1] releasing control token for 'BANU_Defender_2' [2] [Team_CGP4][Vehicle]")
    }
    const KEEGER: u64 = 1_123_010_922;
    const SPACE: u64 = 2_627_827_560;

    /// Plays log lines, each as it's written, with a look every second in between; how many landings.
    fn play(a: &mut Arrivals, lines: &[String], late_ms: i64) -> usize {
        let (mut n, mut clock) = (0, 0i64);
        for l in lines {
            let e = parse_line(l).unwrap_or_else(|| panic!("not read: {l}"));
            let ms = crate::gamelog::utc_of(&e).expect("its time") + late_ms;
            while clock > 0 && clock < ms {
                n += usize::from(a.tick(clock));
                clock += 1000;
            }
            clock = ms;
            a.hear(&e, "Jade", ms);
        }
        for _ in 0..600 {
            n += usize::from(a.tick(clock));
            clock += 1000;
        }
        n
    }
    fn flight() -> Vec<String> {
        vec![
            here("10:03:47.062", 0, KEEGER, 0, KEEGER),
            here("10:31:17.351", KEEGER, 0, 1_624_434_720, SPACE),
            here("10:31:27.731", KEEGER, KEEGER, SPACE, KEEGER),
            here("10:38:51.341", KEEGER, 0, KEEGER, SPACE),
            here("10:48:08.586", KEEGER, LEVSKI, SPACE, LEVSKI),
            seat("10:51:01.000"),
        ]
    }

    #[test]
    fn a_landing_at_levski_counts_once() {
        let mut a = Arrivals::default();
        assert_eq!(play(&mut a, &flight(), 0), 1);
        // Out of another seat there, or through the hangar door and back: the same arrival.
        assert_eq!(play(&mut a, &[seat("11:20:00.000"), here("11:30:00.000", LEVSKI, 0, LEVSKI, SPACE), here("11:30:10.000", LEVSKI, LEVSKI, SPACE, LEVSKI), seat("11:32:00.000")], 0), 0);
        // Away and back is another.
        assert_eq!(play(&mut a, &[here("11:40:00.000", LEVSKI, 0, LEVSKI, SPACE), here("12:10:00.000", LEVSKI, LEVSKI, SPACE, LEVSKI), seat("12:13:00.000")], 0), 1);
    }

    #[test]
    fn what_isnt_a_landing() {
        let n = |l: &[String]| play(&mut Arrivals::default(), l, 0);
        // An old log, or one replayed.
        assert_eq!(play(&mut Arrivals::default(), &flight(), 10 * 60_000), 0);
        // Passing by; landing somewhere else.
        assert_eq!(n(&flight()[..5]), 0);
        assert_eq!(n(&[here("10:48:08.000", LEVSKI, KEEGER, SPACE, KEEGER), seat("10:51:01.000")]), 0);
        // Passing by, then out of the seat in open space.
        let mut v = flight()[..5].to_vec();
        v.extend([here("10:49:00.000", LEVSKI, 0, LEVSKI, SPACE), seat("10:51:01.000")]);
        assert_eq!(n(&v), 0);
        // Spawning in there, and trying a seat in the hangar.
        assert_eq!(n(&[here("10:03:47.000", 0, LEVSKI, 0, LEVSKI), seat("10:20:00.000")]), 0);
        // The moment after spawning, when the game names one place and then the real one.
        assert_eq!(n(&[here("10:03:47.000", 0, KEEGER, 0, KEEGER), here("10:03:52.000", KEEGER, LEVSKI, KEEGER, LEVSKI), seat("10:20:00.000")]), 0);
        // Losing the ship on the way down: the seat empties, then you wake up elsewhere.
        let mut v = flight();
        v.push(here("10:51:21.000", 0, KEEGER, 0, KEEGER));
        assert_eq!(n(&v), 0);
    }

    fn buys(at: &str) -> String {
        format!("<2026-12-23T{at}Z> [Notice] <CEntityComponentShoppingProvider::SendStandardItemBuyRequest> Sending SShopBuyRequest - playerId[1] shopId[2] shopName[SCShop_XS_NoodleStand] kioskId[3] client_price[12.000000] itemClassGUID[7d1c9d3e-0000-0000-0000-000000000000] itemName[Food_noodles_01] quantity[1] [Team_NAPU][Shops][UI]")
    }
    fn calls(at: &str) -> String {
        format!("<2026-12-23T{at}Z> [Notice] <Deliver request sent> Sending deliver request [4f] to server for entitlement [urn:sc:platform:entitlement:uuid:d1]. [Team_GameServices][ASOP][Entitlement][Insurance]")
    }

    #[test]
    fn a_passenger_lands_too() {
        let n = |l: &[String]| play(&mut Arrivals::default(), l, 0);
        let aboard = |l: Vec<String>| { let mut v = flight()[..5].to_vec(); v.extend(l); v };
        // Never at the controls: the first errand there counts, and only the first.
        assert_eq!(n(&aboard(vec![buys("10:55:00.000"), buys("10:56:00.000"), calls("11:05:00.000")])), 1);
        assert_eq!(n(&aboard(vec![calls("10:55:00.000")])), 1);
        // The pilot is counted out of the seat, not again at the noodle stand.
        assert_eq!(n(&aboard(vec![seat("10:51:01.000"), buys("10:55:00.000")])), 1);
        // Hours later it's no arrival; nor is shopping where you woke up, or somewhere else.
        assert_eq!(n(&aboard(vec![buys("12:30:00.000")])), 0);
        assert_eq!(n(&[here("10:03:47.000", 0, LEVSKI, 0, LEVSKI), buys("10:20:00.000")]), 0);
        assert_eq!(n(&[flight()[0].clone(), flight()[1].clone(), flight()[2].clone(), buys("10:33:00.000")]), 0);
    }

    /// Real logs, as they were and with the pilot's seat taken out of them, as a passenger's would be:
    /// STARSCREEN_LOGS is a folder of them, STARSCREEN_ME the player.
    #[test]
    #[ignore]
    fn arrivals_in_real_logs() {
        let me = std::env::var("STARSCREEN_ME").unwrap();
        for f in std::fs::read_dir(std::env::var("STARSCREEN_LOGS").unwrap()).unwrap().flatten() {
            let text = String::from_utf8_lossy(&std::fs::read(f.path()).unwrap()).into_owned();
            for passenger in [false, true] {
                let (mut a, mut clock, mut out) = (Arrivals::default(), 0i64, Vec::new());
                for (line, e) in text.lines().filter_map(|l| Some((l, parse_line(l)?))) {
                    let Some(ms) = crate::gamelog::utc_of(&e) else { continue };
                    while clock > 0 && clock < ms {
                        if a.tick(clock) {
                            out.push(line[12..20].to_owned());
                        }
                        clock += 1000;
                    }
                    clock = clock.max(ms);
                    if !(passenger && matches!(e, LogEvent::LeftSeat { .. })) {
                        a.hear(&e, &me, ms);
                    }
                }
                println!("{:?} passenger {passenger}: {out:?}", f.file_name());
            }
        }
    }

    #[test]
    fn levskis_number_is_learned_if_it_changes() {
        let mut a = Arrivals::default();
        let name = "<2026-12-23T10:48:09.000Z> [Notice] <RequestLocationInventory> Player[Jade] requested inventory for Location[Nyx_Levski] [Team_CoreGameplayFeatures][Inventory]".to_owned();
        assert_eq!(play(&mut a, &[here("10:48:08.000", KEEGER, 77, SPACE, 77), name, seat("10:51:01.000")], 0), 1);
    }

    fn settings(hail: bool, crew: &str) -> Settings {
        Settings { hail, crew: crew.into(), ..Default::default() }
    }
    /// What would be sent, in order.
    fn run(s: &Settings, said: &str, answer: (u16, &str)) -> (Vec<String>, Option<Told>) {
        let sent = std::cell::RefCell::new(Vec::new());
        let (song, who) = split(said);
        let form = |f: &[(&str, &str)]| f.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
        let (_, told) = request_with(s, &song, who.as_ref(), "Jade", |f| {
            sent.borrow_mut().push(form(f));
            Ok((answer.0, answer.1.to_owned()))
        }, |song, user| {
            sent.borrow_mut().push(format!("song={song}&username={user}"));
            Outcome { queued: true, asked: song.into(), song: song.into(), reply: String::new() }
        });
        (sent.into_inner(), told)
    }

    #[test]
    fn it_is_off_by_default_and_then_sends_nothing() {
        assert!(!Settings::default().hail);
        assert!(!serde_json::from_str::<Settings>("{}").unwrap().hail);
        land(&settings(false, "Black Star"), "Jade", |_| panic!("sent something"));
        let (sent, told) = run(&settings(false, "Black Star"), "andromedik for my crew", (200, "The station heard you."));
        assert_eq!((sent, told), (vec!["song=andromedik&username=Jade".to_owned()], Some(Told::Off)));
    }

    #[test]
    fn a_landing_sends_a_name_and_nothing_else() {
        let mut sent = Vec::new();
        land(&settings(true, "Black Star"), "Jade!", |f| {
            sent.push(f.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&"));
            Ok((503, "try later".into()))
        });
        // (And isn't tried again.)
        assert_eq!(sent, ["kind=landed&username=Jade"]);
        land(&settings(true, ""), " ", |_| panic!("no name to say"));
    }

    #[test]
    fn who_its_for_goes_before_the_song() {
        let s = settings(true, "Black Star");
        let (sent, told) = run(&s, "andromedik for my crew", (200, "The station heard you.\n"));
        assert_eq!(sent, ["kind=crew&username=Jade&crew=Black Star", "song=andromedik&username=Jade"]);
        assert_eq!(told, Some(Told::Heard("Black Star".into())));
        // Refused, or answered with anything else: the song still goes, and she says so.
        for a in [(400, "no"), (503, "The station heard you."), (200, "Something else")] {
            let (sent, told) = run(&s, "andromedik for team exile", a);
            assert_eq!(sent, ["kind=crew&username=Jade&crew=Team Exile", "song=andromedik&username=Jade"]);
            assert_eq!(told, Some(Told::Missed("Team Exile".into())));
        }
        assert_eq!(run(&settings(true, " ?! "), "andromedik for my crew", (200, "")).1, Some(Told::NoName));
        assert_eq!(run(&s, "andromedik", (200, "")), (vec!["song=andromedik&username=Jade".to_owned()], None));
    }

    #[test]
    fn a_crew_name_is_cleaned() {
        assert_eq!(clean_crew("  <b>Black   Star</b> & Co!! "), "b Black Star b Co");
        assert_eq!(clean_crew("Rook's Nest 7"), "Rooks Nest 7");
        assert_eq!(clean_crew("★☆"), "");
        assert_eq!(clean_crew(&"long name ".repeat(9)).chars().count(), 29);
        assert_eq!(clean_crew("Чёрная звезда"), "Чёрная звезда");
        for (said, is) in [("We're called Team Exile.", "Team Exile"), ("black star", "Black Star"), ("It's the Rooks", "the Rooks"), ("my crew is called exile", "Exile")] {
            assert_eq!(crew_answer(said), is, "{said}");
        }
    }

    #[test]
    fn who_a_song_is_for() {
        let named = |n: &str| Some(Who::Named(n.into()));
        for (t, song, who) in [
            ("andromedik for my crew", "andromedik", Some(Who::Mine)),
            ("play andromedik for my crew on the radio", "play andromedik on the radio", Some(Who::Mine)),
            ("andromedik for team exile", "andromedik", named("team exile")),
            ("andromedik for the black star crew", "andromedik", named("black star crew")),
            ("andromedik for the crew of the rook", "andromedik", named("the rook")),
            ("waiting for tonight for crew black star", "waiting for tonight", named("black star")),
            ("music for airports", "music for airports", None),
            ("waiting for tonight", "waiting for tonight", None),
            ("a song for you", "a song for you", None),
        ] {
            assert_eq!(split(t), (song.to_owned(), who.clone()), "{t}");
            assert_eq!(split(&join("x", who.as_ref())), ("x".to_owned(), who), "{t}");
        }
    }

    /// The web host turns a first visit away with its browser check: the page is looked at until
    /// that's settled, and only then is the form sent, once.
    #[test]
    fn past_the_hosts_check_and_then_sent_once() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/novahail.php", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (code, body) in [("409 Conflict", "<script>document.cookie = \"humans_21909=1\"; document.location.reload(true)</script>"), ("405 Method Not Allowed", "no"), ("200 OK", "The station heard you.\n")] {
                let (mut c, _) = l.accept().unwrap();
                c.set_read_timeout(Some(std::time::Duration::from_millis(400))).unwrap();
                let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
                while let Ok(n) = c.read(&mut buf) {
                    got.extend_from_slice(&buf[..n]);
                    let t = String::from_utf8_lossy(&got);
                    if n == 0 || (t.starts_with("GET") && t.contains("\r\n\r\n")) || t.ends_with("Star") {
                        break;
                    }
                }
                write!(c, "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                seen.push(String::from_utf8_lossy(&got).into_owned());
            }
            seen
        });
        let (code, body) = crate::radio::station_form(&url, &[("kind", "crew"), ("username", "Jade"), ("crew", "Black Star")]).unwrap();
        assert_eq!((code, body.trim()), (200, "The station heard you."));
        let seen = server.join().unwrap();
        assert!(seen[0].starts_with("GET ") && seen[1].starts_with("GET ") && seen[1].contains("humans_21909=1"));
        assert!(seen[2].starts_with("POST ") && seen[2].contains("humans_21909=1") && seen[2].contains("application/x-www-form-urlencoded"), "{}", seen[2]);
        assert!(seen[2].ends_with("kind=crew&username=Jade&crew=Black+Star") || seen[2].ends_with("kind=crew&username=Jade&crew=Black%20Star"), "{}", seen[2]);
    }
}
