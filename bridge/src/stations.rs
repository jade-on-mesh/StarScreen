//! The radio's stations: The People's Radio (the default), HCN's five, carried with HCN's
//! permission (hcnradio.com), The Base, at its own request (thebase.sc), STR - Space Travel Radio
//! (spacetravelradio.de), and Star Citizen Radio, with its permission (Live365). Picked by their logo on a panel or in the app, or by asking: "play TPR",
//! "play HCN 1", or for a kind of music: "give me a rock station". A station of your own (an address
//! set in Options) joins the list. What each plays is from what it has played and, for The People's
//! Radio, its shows and their week (see `Slot`).

/// A station StarScreen knows, with its logo (square, 192 pixels or more).
pub struct Station {
    pub key: &'static str,
    /// Under its logo.
    pub short: &'static str,
    pub name: &'static str,
    /// Its frequency in the 'verse.
    pub freq: &'static str,
    pub url: &'static str,
    pub logo: &'static [u8],
    /// What it plays, for the companion (and the app).
    pub plays: &'static str,
    /// The kinds of music it's best for: "give me a rock station", "something calm". Each is one
    /// station's only: that's the one played first.
    pub styles: &'static [&'static str],
    /// Other kinds it plays too: next in line when the best one is on already, or another is asked for.
    pub also: &'static [&'static str],
    /// How it's asked for, the first one the plainest (small letters, as said after "play").
    pub said: &'static [&'static str],
}

pub const STATIONS: &[Station] = &[
    Station {
        key: "tpr", short: "TPR", name: "The People's Radio", freq: "1337.0",
        url: crate::radio::DEFAULT_URL,
        logo: include_bytes!("../assets/stations/tpr.jpg"),
        said: &["tpr", "the people's radio", "t p r"],
        plays: "a bit of everything in themed shows: drum and bass, synthwave, techno, house, EDM, dubstep, electro swing, hip hop, R&B, trap, folk and country, ambient, electronic rock and metal, smooth jazz, with adverts and news from the 'verse; the pilot can request songs",
        styles: &["drum and bass", "drum n bass", "dnb", "d n b", "jungle", "liquid", "synthwave", "synth wave", "retrowave", "breakbeat", "breaks", "electro swing", "hip hop", "rap", "r and b", "r&b", "rnb", "trap", "country", "country music", "folk", "folk music", "cyberpunk", "electronic rock", "bass music", "commercials", "adverts", "news", "variety", "bit of everything"],
        also: &["dance", "dance music", "electronic", "electronica", "edm", "e d m", "house", "house music", "techno", "dubstep", "electro", "bass", "party", "upbeat", "swing", "rock", "metal", "ambient", "jazz", "smooth jazz", "talk"],
    },
    Station {
        key: "hcn1", short: "HCN 1", name: "HCN Radio One", freq: "305.5",
        url: "https://hcnradio.ddns.me/stream/1/",
        logo: include_bytes!("../assets/stations/hcn1.jpg"),
        said: &["hcn 1", "hcn one", "hcn radio one", "h c n one", "radio one"],
        plays: "pop, disco, funk, dance and hits from every decade, with jazz at night and some punk and ska",
        styles: &["pop", "pop music", "hits", "greatest hits", "top forty", "top 40", "disco", "funk", "oldies", "eighties", "nineties", "80s", "90s", "upbeat", "feel good", "party", "ska"],
        also: &["dance", "dance music", "house", "house music", "rock", "jazz", "punk", "variety", "bit of everything"],
    },
    Station {
        key: "hcn2", short: "HCN 2", name: "HCN Radio Two", freq: "315.0",
        url: "https://hcnradio.ddns.me/stream/2/",
        logo: include_bytes!("../assets/stations/hcn2.jpg"),
        said: &["hcn 2", "hcn two", "hcn radio two", "h c n two", "radio two"],
        plays: "rock and alternative: classic rock, indie, grunge and gothic, with some hip hop",
        styles: &["rock", "rock and roll", "rock n roll", "classic rock", "alternative", "alternative rock", "alt rock", "indie", "indie rock", "grunge", "punk", "punk rock", "goth", "gothic rock", "guitar"],
        also: &["pop", "hip hop", "rap", "metal", "eighties", "80s", "nineties", "90s"],
    },
    Station {
        key: "investigative", short: "Investigative", name: "HCN Investigative", freq: "319.7",
        url: "https://hcnradio.ddns.me/stream/3/",
        logo: include_bytes!("../assets/stations/investigative.jpg"),
        said: &["hcn investigative", "h c n investigative", "investigative"],
        plays: "hard rock and metal, with news and stories from the 'verse",
        styles: &["metal", "heavy metal", "hard rock", "heavy", "heavy rock", "industrial", "industrial metal", "nu metal", "death metal", "thrash", "thrash metal", "loud", "aggressive"],
        also: &["rock", "hard rock and metal", "talk"],
    },
    Station {
        key: "beats", short: "Beats", name: "HCN Beats", freq: "320.0",
        url: "https://hcnradio.ddns.me/stream/4/",
        logo: include_bytes!("../assets/stations/beats.jpg"),
        said: &["hcn beats", "h c n beats", "beats"],
        plays: "dance and electronic: house, techno and big beat",
        styles: &["dance", "dance music", "house", "house music", "techno", "electronic", "electronica", "electro", "edm", "e d m", "trance", "dubstep", "club", "club music", "rave", "big beat", "beats"],
        also: &["bass", "electronic music", "bass music", "breakbeat", "party", "upbeat"],
    },
    Station {
        key: "classical", short: "Classical", name: "HCN Classical", freq: "317.9",
        url: "https://hcnradio.ddns.me/stream/5/",
        logo: include_bytes!("../assets/stations/classical.jpg"),
        said: &["hcn classical", "h c n classical", "classical", "classical music"],
        plays: "jazz, swing and big band, and classical music",
        styles: &["classical", "classical music", "jazz", "smooth jazz", "swing", "big band", "bebop", "blues", "orchestra", "orchestral", "symphony", "opera", "piano", "violin", "baroque", "mozart", "vivaldi"],
        also: &["instrumental", "lounge"],
    },
    Station {
        // (2001 until The Base picks its own.)
        key: "thebase", short: "The Base", name: "The Base", freq: "2001.0",
        url: "https://listen.thebase.sc/",
        logo: include_bytes!("../assets/stations/thebase.jpg"),
        said: &["the base", "the base radio", "base radio"],
        plays: "film and game soundtracks round the clock, with live talk shows, interviews and DJ sets",
        styles: &["soundtrack", "soundtracks", "film music", "movie music", "game music", "video game music", "film scores", "movie scores", "scores", "epic", "cinematic", "talk", "talk show", "talk shows", "interviews"],
        also: &["orchestral", "orchestra", "classical", "instrumental"],
    },
    Station {
        // (1701 until STR picks its own: it's the port their streams have.)
        key: "str", short: "STR", name: "Space Travel Radio", freq: "1701.0",
        url: "https://spacetravelradio.de:2893/stream/3/",
        logo: include_bytes!("../assets/stations/str.jpg"),
        said: &["str", "space travel radio", "s t r"],
        plays: "ambient, chillout and space music, calm and mostly without words",
        styles: &["ambient", "chill", "chillout", "chill out", "chilled", "chilled out", "calm", "calming", "relaxing", "relaxed", "mellow", "soothing", "peaceful", "quiet", "downtempo", "down tempo", "lounge", "easy listening", "space music", "space pop", "spacey", "atmospheric", "new age", "meditation", "dreamy", "instrumental", "lo fi", "lofi"],
        also: &["soundtrack", "soundtracks", "electronic"],
    },
    Station {
        // (2012, the year Star Citizen was announced, until the station picks its own.)
        key: "scr", short: "SC Radio", name: "Star Citizen Radio", freq: "2012.0",
        url: "https://streaming.live365.com/a31263",
        logo: include_bytes!("../assets/stations/scr.jpg"),
        said: &["star citizen radio", "sc radio", "s c radio", "s c r"],
        plays: "alternative and modern rock, mostly from the nineties and two thousands, with news and adverts from the 'verse",
        styles: &["modern rock", "pop punk", "post grunge", "two thousands", "2000s", "2000s rock", "90s rock", "nineties rock"],
        also: &["rock", "alternative", "alternative rock", "alt rock", "grunge", "punk", "punk rock", "nu metal", "nineties", "90s", "guitar", "news", "adverts", "commercials"],
    },
];

/// The key of the station whose address you set yourself.
pub const OWN: &str = "own";

pub fn by_key(key: &str) -> Option<&'static Station> {
    STATIONS.iter().find(|s| s.key == key)
}

/// A station's place in the list the panels show; your own comes last.
pub fn place(key: &str) -> u8 {
    STATIONS.iter().position(|s| s.key == key).unwrap_or(STATIONS.len()) as u8
}

/// The key of the station at a place in that list.
pub fn at(place: usize) -> &'static str {
    STATIONS.get(place).map_or(OWN, |s| s.key)
}

/// The short names, as the panels get them: "TPR|HCN 1|...".
pub fn names(own: bool) -> String {
    let mut v: Vec<&str> = STATIONS.iter().map(|s| s.short).collect();
    if own {
        v.push("Your own");
    }
    v.join("|")
}

/// How big each logo is on the panels' sheet of them.
const TILE: usize = 96;

/// Every logo, one under the other in the list's order: picture kind 15, sent to a panel once.
pub static SHEET: std::sync::LazyLock<std::sync::Arc<crate::planet::PlanetTex>> = std::sync::LazyLock::new(|| {
    let mut px = Vec::with_capacity(TILE * TILE * STATIONS.len());
    for s in STATIONS {
        match crate::placepics::to_rgb565(s.logo) {
            Ok((w, h, p)) => px.extend(crate::radio::square(&p, w as usize, h as usize, TILE)),
            Err(_) => px.resize(px.len() + TILE * TILE, 0),
        }
    }
    // Numbered by what's in it, so a panel that kept an older StarScreen's sheet takes the new one.
    let rev = px.iter().fold(0x811C_9DC5u32, |a, p| (a ^ u32::from(*p)).wrapping_mul(16_777_619)) & 0x7FFF_FFFF;
    std::sync::Arc::new(crate::planet::PlanetTex { kind: 15, rev: rev.max(1) as i32, w: TILE as u16, h: (TILE * STATIONS.len()) as u16, lat0: 0.0, lon0: 0.0, dlat: 0.0, dlon: 0.0, px: std::sync::Arc::new(px), hd: None })
});

/// What can come before a station's name.
const VERBS: [&str; 4] = ["play", "put on", "tune to", "switch to"];
const MORE_VERBS: [&str; 12] = ["tune in to", "tune into", "tune the radio to", "switch the radio to", "change to", "change the station to", "change the radio to", "listen to", "turn on", "start", "go to", "i want to hear"];

/// "play tpr", "put on hcn 1"...: every station with every verb, for the offline recognisers' word
/// lists and the companion's list of commands.
pub static PHRASES: std::sync::LazyLock<Vec<(String, u8)>> = std::sync::LazyLock::new(|| {
    let mut v = Vec::new();
    for verb in VERBS {
        for (i, s) in STATIONS.iter().enumerate() {
            v.extend(s.said.iter().map(|n| (format!("{verb} {n}"), i as u8)));
        }
    }
    // The first few kinds of each, so the offline recognisers know the words.
    for (i, s) in STATIONS.iter().enumerate() {
        v.extend(s.styles.iter().filter(|x| !x.contains(|c: char| c.is_ascii_digit())).take(4).map(|x| (format!("play some {x}"), i as u8)));
    }
    v
});

/// A station's name as it was heard, evened out: letters said one by one, numbers in words,
/// what recognisers make of "HCN".
fn even(t: &str) -> String {
    let mut w: Vec<&str> = t.split_whitespace().filter(|x| !matches!(*x, "station" | "channel" | "the" | "number" | "point")).collect();
    for x in &mut w {
        *x = match *x {
            "one" | "won" => "1",
            "two" | "to" | "too" => "2",
            "hcm" | "hcan" | "hdn" | "acn" | "hsn" => "hcn",
            "beat" | "beets" => "beats",
            "classic" | "classics" => "classical",
            "investigates" | "investigation" | "investigations" => "investigative",
            "peoples" => "people's",
            "bass" | "bays" => "base",
            o => o,
        };
    }
    let mut s = format!(" {} ", w.join(" ")).replace(" star citizens ", " star citizen ");
    for (a, b) in [(" h c n ", " hcn "), (" h c and ", " hcn "), (" hc and ", " hcn "), (" hc n ", " hcn "), (" t p r ", " tpr "), (" s t r ", " str "), (" str radio ", " str "), (" tp r ", " tpr "), (" hcn1 ", " hcn 1 "), (" hcn2 ", " hcn 2 "), (" hcn radio ", " hcn "), (" tpr radio ", " tpr ")] {
        s = s.replace(a, b);
    }
    s.trim().to_owned()
}

/// How someone asks for a kind of music, and the words around it that don't say which.
const WANT: [&str; 34] = [
    "i'd like to hear", "i would like to hear", "i'd like to listen to", "i'd like", "i would like", "i wanna hear", "i want to hear", "i wanna listen to", "i want to listen to", "i wanna", "i want", "i feel like hearing", "i feel like",
    "i'm in the mood for", "in the mood for", "i could go for", "give me", "give us", "gimme", "get me", "find me", "find", "play me", "play us", "play", "put on", "put", "switch to", "switch the radio to", "change to", "tune to", "tune in to", "let me hear", "how about",
];
const FILLER: [&str; 41] = [
    "movie", "film", "video", "show", "mix", "some", "a", "an", "the", "any", "something", "more", "good", "nice", "great", "really", "little", "bit", "of", "kind", "type", "that's", "with", "music", "musics", "station", "stations", "radio", "channel", "tunes", "tune", "songs", "song", "tracks", "stuff", "vibes", "on", "to", "fly", "sounds", "sound",
];

/// "Another rock station", "some other dance music".
const OTHER: [&str; 7] = ["and", "or", "other", "another", "different", "else", "new"];

/// The station for a kind of music asked for: "I'd like to hear some ambient", "give me a rock
/// station", "put on something calm". Every word has to be about the music, so "play Rock the Casbah"
/// stays a song. `on`: the station playing now.
pub fn by_style(t: &str, on: Option<u8>) -> Option<u8> {
    by_style_at(t, on, || airing(&week(), chrono::Utc::now().timestamp()).cloned())
}

/// The same, with the show that's on The People's Radio: what it plays in some shows only counts
/// while one of those is on.
fn by_style_at(t: &str, on: Option<u8>, show: impl Fn() -> Option<Slot>) -> Option<u8> {
    let rest = WANT.iter().filter_map(|v| t.strip_prefix(v).filter(|r| r.starts_with(' '))).min_by_key(|r| r.len())?;
    // Longest names first, so "hard rock" isn't rock and "dance music" is taken whole.
    let mut all: Vec<&str> = STATIONS.iter().flat_map(|s| s.styles.iter().chain(s.also)).copied().collect();
    all.sort_unstable_by_key(|x| (std::cmp::Reverse(x.len()), *x));
    all.dedup();
    let whole = format!(" {} ", rest.trim());
    let mut left = whole.clone();
    let mut kinds: Vec<(usize, &str)> = Vec::new();
    for x in all {
        let w = format!(" {x} ");
        if left.contains(&w) {
            left = left.replace(&w, "  ");
            kinds.push((whole.find(&w).unwrap_or(0), x));
        }
    }
    if left.split_whitespace().any(|w| !FILLER.contains(&w) && !OTHER.contains(&w)) {
        return None;
    }
    // The kind named first counts most; a station that plays more of what was named goes ahead.
    kinds.sort_unstable();
    let lead = kinds.first()?.1;
    let show = show();
    let mut fit: Vec<(u8, usize, u8)> = STATIONS
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let rank = if s.styles.contains(&lead) { 0 } else if !s.also.contains(&lead) {
                return None;
            } else if s.key != "tpr" || show.as_ref().is_some_and(|x| plays_kind(x, lead)) {
                1
            } else {
                2
            };
            let more = kinds.iter().filter(|(_, k)| s.styles.contains(k) || s.also.contains(k)).count();
            Some((rank, usize::MAX - more, i as u8))
        })
        .collect();
    fit.sort_unstable();
    WANTED.lock().expect("wanted").replace((lead, std::time::Instant::now()));
    fit.retain(|f| f.0 < 2 || on == Some(f.2));
    // The best is on already, or it's another one they want: the next that plays it.
    match on.and_then(|on| fit.iter().position(|f| f.2 == on)) {
        Some(at) => Some(fit[(at + 1) % fit.len()].2),
        None => fit.first().map(|f| f.2),
    }
}

/// The stations and what they play, as the companion is told.
pub fn guide() -> String {
    let mut g = STATIONS.iter().map(|s| format!("{} (say \"play {}\"): {}", s.name, s.said[0], s.plays)).collect::<Vec<_>>().join(". ");
    let week = week();
    let now = chrono::Utc::now().timestamp();
    if let Some(s) = airing(&week, now) {
        g += &format!(". On The People's Radio now: {} ({}), until {}", s.show, s.genres.join(", "), clock(s.end));
    }
    let next: Vec<String> = week.iter().filter(|s| s.start > now && s.start < now + 86_400).map(|s| format!("{} {} ({})", clock(s.start), s.show, s.genres.join(", "))).collect();
    if !next.is_empty() {
        g += &format!(". Later there, in the pilot's own time: {}", next.join("; "));
    }
    g
}

/// The kind of music last asked for, for the line that says what's coming on.
static WANTED: std::sync::Mutex<Option<(&'static str, std::time::Instant)>> = std::sync::Mutex::new(None);

/// One show in The People's Radio's week, from the schedule on its own site: when it starts and ends
/// (Unix time), its name and its genres.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub start: i64,
    pub end: i64,
    pub show: String,
    pub genres: Vec<String>,
}

const WEEK_URL: &str = "https://thepeoplesradio.space/peoples_embed/wp-json/radio/schedule/";
/// The week as it was last fetched, and when to ask again.
static WEEK: std::sync::Mutex<(Vec<Slot>, Option<std::time::Instant>)> = std::sync::Mutex::new((Vec::new(), None));

/// The shows known now; asked for in the background when there are none or they're half a day old.
pub fn week() -> Vec<Slot> {
    let mut w = WEEK.lock().expect("week");
    let now = std::time::Instant::now();
    if !cfg!(test) && w.1.is_none_or(|t| now >= t) {
        w.1 = Some(now + std::time::Duration::from_secs(600));
        std::thread::spawn(|| {
            let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(30)).user_agent("StarScreen-bridge").build();
            let got = agent.get(WEEK_URL).call().map_err(anyhow::Error::from).and_then(|r| Ok(r.into_json::<serde_json::Value>()?));
            match got.map(|j| slots(&j)) {
                Ok(s) if !s.is_empty() => *WEEK.lock().expect("week") = (s, Some(std::time::Instant::now() + std::time::Duration::from_secs(12 * 3600))),
                Ok(_) => tracing::info!("The People's Radio's schedule has no shows StarScreen can read"),
                Err(e) => tracing::info!("The People's Radio's schedule didn't come: {e}"),
            }
        });
    }
    w.0.clone()
}

/// The shows in the station's schedule, soonest first. Its times are UTC; anything else isn't read.
fn slots(j: &serde_json::Value) -> Vec<Slot> {
    if !j["timezone"].as_str().is_some_and(|z| matches!(z, "UTC" | "UTC0" | "UTC+0")) {
        return Vec::new();
    }
    let at = |d: &str, t: &str| chrono::NaiveDateTime::parse_from_str(&format!("{d} {t}"), "%Y-%m-%d %H:%M").ok().map(|x| x.and_utc().timestamp());
    let list = |v: &serde_json::Value| -> Vec<serde_json::Value> {
        match v {
            serde_json::Value::Array(a) => a.clone(),
            serde_json::Value::Object(o) => o.values().cloned().collect(),
            _ => Vec::new(),
        }
    };
    let mut v: Vec<Slot> = list(&j["schedule"])
        .iter()
        .flat_map(|d| list(d))
        .filter_map(|s| {
            let start = at(s["date"].as_str()?, s["start"].as_str()?)?;
            let mut end = at(s["date"].as_str()?, s["end"].as_str()?)?;
            if end <= start {
                end += 86_400;
            }
            let plain = |x: &str| x.replace("&amp;", "&").replace("&#038;", "&").replace("&#8217;", "'");
            Some(Slot { start, end, show: plain(s["show"]["name"].as_str()?), genres: list(&s["show"]["genres"]).iter().filter_map(|g| g.as_str().map(plain)).collect() })
        })
        .collect();
    v.sort_by_key(|s| s.start);
    // A show over midnight comes in two pieces, up to 23:59 and from 00:00.
    v.dedup_by(|b, a| {
        let one = a.show == b.show && b.start - a.end <= 60;
        if one {
            a.end = b.end;
        }
        one
    });
    v
}

fn airing(week: &[Slot], now: i64) -> Option<&Slot> {
    week.iter().find(|s| s.start <= now && now < s.end)
}

/// A time of day on the pilot's own clock.
fn clock(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default()
}

/// Whether a show with these genres plays a kind of music.
fn plays_kind(s: &Slot, kind: &str) -> bool {
    s.genres.iter().any(|g| {
        let words: &[&str] = match g.to_lowercase().as_str() {
            "ambient" => &["ambient"],
            "cyberpunk & jackrabbit" => &["cyberpunk"],
            "drum & bass" => &["drum and bass", "drum n bass", "dnb", "d n b", "jungle", "liquid", "breakbeat", "breaks"],
            "dubstep & bass music" => &["dubstep", "bass", "bass music"],
            "edm & dance" => &["edm", "e d m", "dance", "dance music", "electronic", "electronica", "party"],
            "electro swing" => &["electro swing", "swing"],
            "electronic rock" => &["electronic rock", "rock"],
            "folk & country" => &["folk", "folk music", "country", "country music"],
            "hip hop" => &["hip hop", "rap"],
            "house" => &["house", "house music"],
            "metal" => &["metal"],
            "news" => &["news"],
            "r&b" => &["r and b", "r&b", "rnb"],
            "smooth jazz" => &["smooth jazz", "jazz"],
            "synthwave" => &["synthwave", "synth wave", "retrowave"],
            "techno" => &["techno"],
            "trap" => &["trap"],
            "various" => &["variety", "bit of everything"],
            _ => &[],
        };
        words.contains(&kind)
    })
}

/// What to add after "Now playing The People's Radio": the show that's on, and when the kind of music
/// just asked for is on, if that isn't now. Empty for the other stations.
pub fn whats_on(key: &str) -> String {
    let wanted = WANTED.lock().expect("wanted").take().filter(|w| w.1.elapsed().as_secs() < 15).map(|w| w.0);
    if key != "tpr" {
        return String::new();
    }
    on_line(&week(), chrono::Utc::now().timestamp(), wanted, clock)
}

/// The radio, for the briefing: what's playing, or the show on The People's Radio when it's off.
pub fn briefly() -> String {
    if crate::radio::PLAYING.load(std::sync::atomic::Ordering::Relaxed) {
        let (name, title) = (crate::radio::STATION.lock().expect("radio").clone(), crate::radio::TITLE.lock().expect("radio").clone());
        return if title.is_empty() { format!("You're listening to {name}.") } else { format!("You're listening to {name}: {title}.") };
    }
    let now = chrono::Utc::now().timestamp();
    airing(&week(), now).map_or(String::new(), |s| format!("On The People's Radio, {} is on until {}.", s.show, clock(s.end)))
}

/// The show that's on and the next, for the panels, while The People's Radio is the station picked.
pub fn publish(at: u8, snap: &mut crate::snapshot::Snapshot) {
    use crate::fields_gen::id;
    let (a, b) = if STATIONS.get(at as usize).is_some_and(|s| s.key == "tpr") { now_next(&week(), chrono::Utc::now().timestamp(), clock) } else { (None, None) };
    for (f, v) in [(id::RADIO_SHOW, a), (id::RADIO_NEXT, b)] {
        snap.put(f, v.map_or(crate::wire::Value::Absent, crate::wire::Value::Str));
    }
}

fn now_next(week: &[Slot], now: i64, clock: impl Fn(i64) -> String) -> (Option<String>, Option<String>) {
    let name = |s: &Slot| crate::wire::truncate_utf8(&s.show.replace('|', "/"), 44).to_owned();
    let on = airing(week, now);
    let next = week.iter().find(|s| s.start > now && s.start < now + 86_400);
    (on.map(|s| format!("{}|until {}", name(s), clock(s.end))), next.map(|s| format!("{}|{}", name(s), clock(s.start))))
}

fn on_line(week: &[Slot], now: i64, wanted: Option<&str>, clock: impl Fn(i64) -> String) -> String {
    let on = airing(week, now);
    let mut l = on.map_or(String::new(), |s| format!(" {} is on until {}.", s.show, clock(s.end)));
    if let Some(k) = wanted.filter(|k| !on.is_some_and(|s| plays_kind(s, k))) {
        if let Some(s) = week.iter().find(|s| s.start > now && s.start < now + 86_400 && plays_kind(s, k)) {
            l += &format!(" For {k}, {} starts at {}.", s.show, clock(s.start));
        }
    }
    l
}

/// The station a sentence asks for ("play hcn 1", "tune in to the people's radio", "switch to 319.7"),
/// folded already (small letters, no punctuation).
pub fn asked(t: &str) -> Option<u8> {
    let rest = VERBS.iter().chain(MORE_VERBS.iter()).filter_map(|v| t.strip_prefix(v).filter(|r| r.starts_with(' '))).min_by_key(|r| r.len())?;
    let rest = rest.trim();
    let going = t.starts_with("go to ") || t.starts_with("start ") || t.starts_with("turn on ");
    let rest = [" on the radio", " on radio"].iter().find_map(|e| rest.strip_suffix(e)).unwrap_or(rest);
    let n = even(rest);
    // "Tune to channel 2012."
    let n = n.strip_prefix("channel ").map(str::to_owned).unwrap_or(n);
    if n == "hcn" {
        return Some(1);
    }
    // "Go to the base" is about a place, not the radio.
    if going && n == "base" && !t.contains("radio") {
        return None;
    }
    STATIONS.iter().position(|s| s.said.iter().any(|x| even(x) == n) || s.freq.replace('.', " ") == n || s.freq.strip_suffix(".0") == Some(n.as_str())).map(|i| i as u8)
}

/// What's said before a station comes on.
pub static ANNOUNCE: std::sync::LazyLock<Vec<Vec<&'static str>>> = std::sync::LazyLock::new(|| {
    STATIONS
        .iter()
        .map(|s| {
            ["Now playing {}.", "Tuning in {}.", "{}, coming up."].iter().map(|l| &*Box::leak(l.replace("{}", s.name).into_boxed_str())).collect()
        })
        .collect()
});

/// HCN sends "Artist - Title - Album", now and then with the artist twice or "(Official Music
/// Video)": without those and the album, as a song is looked up.
pub fn tidy_title(key: &str, title: &str) -> String {
    if matches!(key, "tpr" | "thebase" | "str" | OWN) {
        return title.to_owned();
    }
    // Star Citizen Radio's news is "SCNN - SCNN_EAC", and its apostrophes are backticks.
    if key == "scr" {
        let t = title.replace('_', " ").replace('`', "'");
        return match t.split_once(" - ") {
            Some((a, b)) if !a.is_empty() && b.strip_prefix(a).is_some_and(|r| r.starts_with(' ')) => format!("{a} -{}", &b[a.len()..]),
            _ => t,
        };
    }
    let mut t = title.to_owned();
    for (open, close) in [('(', ')'), ('[', ']')] {
        let mut from = 0;
        while let Some(i) = t[from..].find(open).map(|i| i + from) {
            let Some(j) = t[i..].find(close).map(|j| i + j + 1) else { break };
            let what = t[i..j].to_lowercase();
            if what.contains("video") || what.contains("audio") || what.contains("lyric") || what.contains("visuali") {
                t.replace_range(i..j, "");
            } else {
                from = j;
            }
        }
    }
    let t = t.replace("  ", " ");
    let mut p: Vec<&str> = t.split(" - ").map(str::trim).filter(|x| !x.is_empty()).collect();
    if p.len() > 2 {
        let plain = |x: &str| x.to_lowercase().trim_start_matches("the ").to_owned();
        let artist = plain(p[0]);
        let mut first = true;
        p.retain(|x| std::mem::take(&mut first) || plain(x) != artist);
    }
    if p.len() > 2 {
        p.pop();
    }
    p.join(" - ").trim_end_matches([' ', '-']).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_show_now_and_next() {
        let s = |start, end, show: &str| Slot { start, end, show: show.into(), genres: vec![] };
        let w = [s(100, 200, "Drum & Space"), s(200, 300, "Nitemix"), s(999_999, 1_000_000, "Far off")];
        let c = |t: i64| t.to_string();
        assert_eq!(now_next(&w, 150, c), (Some("Drum & Space|until 200".into()), Some("Nitemix|200".into())));
        assert_eq!(now_next(&w, 250, c), (Some("Nitemix|until 300".into()), None));
        assert_eq!(now_next(&[], 250, c), (None, None));
    }

    #[test]
    fn hears_stations() {
        for (t, k) in [
            ("play tpr", "tpr"), ("play t p r", "tpr"), ("play the people's radio", "tpr"), ("play the peoples radio", "tpr"), ("tune in to the people's radio", "tpr"),
            ("play hcn 1", "hcn1"), ("play hcn one", "hcn1"), ("play h c n 1", "hcn1"), ("play hcn radio one", "hcn1"), ("play hcn1", "hcn1"), ("play hcn won", "hcn1"), ("play radio one", "hcn1"), ("play hcn", "hcn1"), ("play hc and one", "hcn1"),
            ("switch to hcn two", "hcn2"), ("play hcn radio 2", "hcn2"), ("play hcn too", "hcn2"),
            ("play hcn investigative", "investigative"), ("play hcn beats", "beats"), ("put on beats", "beats"), ("play hcn classical", "classical"), ("play classical on the radio", "classical"),
            ("tune to 305 5", "hcn1"), ("tune to 320", "beats"), ("tune the radio to 317 point 9", "classical"), ("tune to 1337", "tpr"),
            ("play the base", "thebase"), ("play the base radio", "thebase"), ("play the bass", "thebase"), ("tune in to the base", "thebase"), ("tune to 2001", "thebase"), ("go to the base radio", "thebase"),
            ("play str", "str"), ("play s t r", "str"), ("play space travel radio", "str"), ("tune in to space travel radio", "str"), ("tune to 1701", "str"),
            ("play star citizen radio", "scr"), ("play sc radio", "scr"), ("play s c radio", "scr"), ("switch to star citizens radio", "scr"), ("put on star citizen radio", "scr"), ("tune to 2012", "scr"), ("tune to channel 2012", "scr"), ("switch to channel 1337", "tpr"), ("go to channel 305 5", "hcn1"), ("put on channel 2001 point 0", "thebase"),
        ] {
            assert_eq!(asked(t).map(|i| STATIONS[i as usize].key), Some(k), "{t}");
        }
        for t in ["play the radio", "play daft punk on the radio", "play one", "hcn 1", "playing tpr", "switch to one", "play beats by dre on the radio", "tell me about hcn", "go to the base", "go to base", "play bass guitar", "start space travel"] {
            assert_eq!(asked(t), None, "{t}");
        }
    }

    #[test]
    fn a_kind_of_music_finds_its_station() {
        for (t, k) in [
            ("i'd like to hear some ambient", "str"), ("i wanna hear dance music", "beats"), ("give me a rock station", "hcn2"), ("play some jazz", "classical"),
            ("put on something calm", "str"), ("play some heavy metal", "investigative"), ("give me some hard rock", "investigative"), ("i want to hear some drum and bass", "tpr"),
            ("find me a techno station", "beats"), ("i'm in the mood for some synthwave", "tpr"), ("play some movie soundtracks", "thebase"), ("play something relaxing", "str"),
            ("play some chill ambient music", "str"), ("i want some pop music on the radio", "hcn1"), ("play classic rock", "hcn2"), ("switch to a classical music station", "classical"),
            ("i'd like some music to fly to that's relaxing", "str"), ("give me a talk station", "thebase"), ("play some rock or metal", "hcn2"), ("play some 80s music", "hcn1"),
            ("play some hip hop", "tpr"), ("i wanna hear some country music", "tpr"), ("give me an electro swing show", "tpr"), ("i'd like some r and b", "tpr"), ("give me a punk station", "hcn2"), ("play some smooth jazz", "classical"),
            ("play some modern rock", "scr"), ("give me some pop punk", "scr"), ("play some 2000s rock", "scr"),
        ] {
            assert_eq!(by_style(t, None).map(|i| STATIONS[i as usize].key), Some(k), "{t}");
        }
        for t in ["play rock the casbah", "play house of the rising sun", "play some music", "play the radio", "give me a weapon", "i want to dance with somebody", "i want a ship", "find me a house on microtech", "play epic by faith no more", "put the gear down"] {
            assert_eq!(by_style(t, None), None, "{t}");
        }
        // The best one's on already, or another is wanted: the next that plays it, and round again.
        let at = |k: &str| Some(place(k));
        assert_eq!(by_style("give me some dance music", at("beats")), at("hcn1"));
        assert_eq!(by_style("give me another dance station", at("tpr")), at("beats"));
        let edm = || Some(Slot { start: 0, end: 1, show: "EDM Frontiers".into(), genres: vec!["EDM & Dance".into()] });
        assert_eq!(by_style_at("give me another dance station", at("beats"), edm), at("tpr"));
        assert_eq!(by_style_at("give me another dance station", at("tpr"), edm), at("hcn1"));
        assert_eq!(by_style_at("give me a dance station", at("str"), edm), at("beats"));
        assert_eq!(by_style("give me another dance station", at("hcn1")), at("beats"));
        assert_eq!(by_style("give me a rock station", at("str")), at("hcn2"));
        // Nobody else plays it: it stays.
        assert_eq!(by_style("play some ambient", at("str")), at("str"));
        // Each kind is best on one station, and "also" doesn't repeat it.
        for s in STATIONS {
            assert!(s.also.iter().all(|x| !s.styles.contains(x)), "{}", s.key);
        }
        let mut all: Vec<&str> = STATIONS.iter().flat_map(|s| s.styles.iter().copied()).collect();
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n);
    }

    #[test]
    fn the_peoples_radios_week() {
        let show = |date: &str, a: &str, b: &str, n: &str, g: &str| serde_json::json!({"date": date, "start": a, "end": b, "show": {"name": n, "genres": [g]}});
        let j = serde_json::json!({"timezone": "UTC0", "schedule": {
            "Monday": [show("2026-12-28", "00:00", "01:00", "Deep Bass Mission", "Dubstep &amp; Bass Music"), show("2026-12-28", "01:05", "03:00", "Drum & Space", "Drum &amp; Bass")],
            "Sunday": {"0": show("2026-12-27", "22:00", "23:00", "Galactic Rotation", "Various"), "1": show("2026-12-27", "23:05", "23:59", "Deep Bass Mission", "Dubstep &amp; Bass Music")},
        }});
        let w = slots(&j);
        assert_eq!(w.iter().map(|s| s.show.as_str()).collect::<Vec<_>>(), ["Galactic Rotation", "Deep Bass Mission", "Drum & Space"]);
        assert_eq!(w[1].end - w[1].start, 55 * 60 + 3600);
        assert_eq!(w[2].genres, ["Drum & Bass"]);
        let hm = |t: i64| chrono::DateTime::from_timestamp(t, 0).unwrap().format("%H:%M").to_string();
        let now = w[0].start + 60;
        assert_eq!(on_line(&w, now, None, hm), " Galactic Rotation is on until 23:00.");
        assert_eq!(on_line(&w, now, Some("drum and bass"), hm), " Galactic Rotation is on until 23:00. For drum and bass, Drum & Space starts at 01:05.");
        assert_eq!(on_line(&w, w[2].start, Some("drum and bass"), hm), " Drum & Space is on until 03:00.");
        assert_eq!(on_line(&w, now, Some("country"), hm), " Galactic Rotation is on until 23:00.");
        assert_eq!(on_line(&[], now, Some("country"), hm), "");
        // Times in another zone aren't guessed at.
        assert!(slots(&serde_json::json!({"timezone": "America/New_York", "schedule": j["schedule"]})).is_empty());
        // Every kind a show can have is one The People's Radio is found by.
        let tpr = by_key("tpr").unwrap();
        for g in ["Ambient", "Drum & Bass", "EDM & Dance", "Hip Hop", "House", "Synthwave", "Techno", "Trap", "Folk & Country", "R&B"] {
            let s = Slot { start: 0, end: 1, show: String::new(), genres: vec![g.into()] };
            assert!(tpr.styles.iter().chain(tpr.also).any(|k| plays_kind(&s, k)), "{g}");
        }
    }

    #[test]
    fn tidies_hcn_titles() {
        assert_eq!(tidy_title("hcn2", "22Gz - Spin The Block - Single"), "22Gz - Spin The Block");
        assert_eq!(tidy_title("beats", "The Prodigy - Warrior’s Dance - Invaders Must Die"), "The Prodigy - Warrior’s Dance");
        assert_eq!(tidy_title("classical", "Charlie Parker - Charlie Parker - 'My Little Suede Shoes' (C.P. Sextet - 1951) - Single"), "Charlie Parker - 'My Little Suede Shoes' (C.P. Sextet - 1951)");
        assert_eq!(tidy_title("hcn1", "Nelly Furtado - Turn Off The Light (Official Music Video) - Single"), "Nelly Furtado - Turn Off The Light");
        assert_eq!(tidy_title("investigative", "Ambush - AMBUSH - Come Angel Of Night (Lyric Video) - Napalm Records"), "Ambush - Come Angel Of Night");
        assert_eq!(tidy_title("classical", "Miles Davis Quintet - If I Were A Bell - The Miles Davis Quintet - Relaxin'"), "Miles Davis Quintet - If I Were A Bell");
        assert_eq!(tidy_title("hcn1", "HCN News"), "HCN News");
        assert_eq!(tidy_title("scr", "SCNN - SCNN_EAC"), "SCNN - EAC");
        assert_eq!(tidy_title("scr", "The Offspring - You`re Gonna Go Far, Kid"), "The Offspring - You're Gonna Go Far, Kid");
        assert_eq!(tidy_title("scr", "Red Hot Chili Peppers - Snow (Hey Oh)"), "Red Hot Chili Peppers - Snow (Hey Oh)");
        assert_eq!(tidy_title("tpr", "The People's Radio News - The Deep Dive - One"), "The People's Radio News - The Deep Dive - One");
    }

    #[test]
    fn the_panels_sheet() {
        assert_eq!((SHEET.w, SHEET.h as usize, SHEET.px.len()), (96, 96 * STATIONS.len(), 96 * 96 * STATIONS.len()));
        assert_eq!(names(false).split('|').count(), STATIONS.len());
        assert_eq!((at(place("beats") as usize), at(place(OWN) as usize)), ("beats", OWN));
        if let Ok(f) = std::env::var("STARSCREEN_SHEET") {
            std::fs::write(f, crate::planet::payloads(&SHEET).iter().flat_map(|p| p[10..].to_vec()).collect::<Vec<u8>>()).unwrap();
        }
    }

    #[test]
    fn logos_open() {
        for s in STATIONS {
            assert!(crate::radio::decode_art(s.logo).is_some(), "{}", s.key);
        }
    }
}
