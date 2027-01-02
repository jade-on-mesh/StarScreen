//! StarScreen on the deck of a Corsair Galleon 100 SD: its twelve keys, the screen above them, the two
//! dials, and the keyboard's own lights. It shows what suits the moment (flying, a jump, coming in to
//! land, a missile), and between those the page you picked. The keyboard itself is in ../galleon.
//!
//! StarScreen has the deck while the game is running, and gives it back after. Keys do what a touch on
//! a panel does, by the same way: nothing here plays the game.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use galleon::icons::{self, Icon};
use galleon::look::{bytes, contrast, mix, At, Canvas, Rgb};
use galleon::proto::{self, Event, Frame};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};

use crate::fields_gen::id;
use crate::panels::{ActionRequest, Published, Shared};
use crate::shipmodel::ShipModel;
use crate::snapshot::Snapshot;
use crate::wire::{LinkState, PanelCmd, Value};

// ---- Settings --------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The deck: keys, screen and dials.
    pub deck: bool,
    /// The keyboard's lights.
    pub lights: bool,
    /// 10 to 100 %.
    pub brightness: u8,
    /// "theme" for the ship maker's color, or "#RRGGBB".
    pub key_color: String,
    /// How bright the keys are when nothing's happening, 0 to 100 %.
    pub key_level: u8,
    /// The twelve keys are a number pad.
    pub numpad: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config { deck: false, lights: false, brightness: 80, key_color: "theme".into(), key_level: 45, numpad: false }
    }
}

fn file(dir: &Path) -> PathBuf {
    dir.join("deck.json")
}

pub static CONFIG: LazyLock<Mutex<Config>> =
    LazyLock::new(|| Mutex::new(std::fs::read(file(&crate::paths::data_dir())).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()));

pub fn save(dir: &Path, mut c: Config) -> std::io::Result<()> {
    c.brightness = c.brightness.clamp(10, 100);
    c.key_level = c.key_level.min(100);
    if color_of(&c.key_color).is_none() {
        c.key_color = "theme".into();
    }
    std::fs::create_dir_all(dir)?;
    std::fs::write(file(dir), serde_json::to_vec_pretty(&c)?)?;
    *CONFIG.lock().expect("deck config") = c;
    Ok(())
}

fn color_of(s: &str) -> Option<Rgb> {
    s.strip_prefix('#').filter(|h| h.len() == 6).and_then(|h| Rgb::from_str_radix(h, 16).ok())
}

/// How it's going, for the app: the deck, then the lights.
pub static STATUS: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));

// ---- Colors: the panels' own themes ----------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub bg: Rgb,
    pub panel: Rgb,
    pub line: Rgb,
    pub text: Rgb,
    pub dim: Rgb,
    pub accent: Rgb,
    pub on_accent: Rgb,
    pub ok: Rgb,
    pub caution: Rgb,
    pub on_caution: Rgb,
    pub warning: Rgb,
    pub on_warning: Rgb,
}

/// Read out of the firmware's own table, so the deck can't drift from the panels: (code, makers, colors).
static THEMES: LazyLock<Vec<(String, String, Theme)>> = LazyLock::new(|| {
    let src = include_str!("../../firmware/lib/vmfd_core/src/vmfd_theme.c");
    src.split("{ .code = \"")
        .skip(1)
        .filter_map(|t| {
            let t = t.split("},").next()?;
            let quoted = |k: &str| t.split_once(k).and_then(|(_, r)| r.split('"').nth(1)).unwrap_or("").to_owned();
            let c = |k: &str| t.split_once(&format!(".{k} = 0x")).and_then(|(_, r)| Rgb::from_str_radix(r.get(..6)?, 16).ok());
            let th = Theme {
                bg: c("bg")?, panel: c("panel")?, line: c("line")?, text: c("text")?, dim: c("dim")?, accent: c("accent")?, on_accent: c("on_accent")?,
                ok: c("ok")?, caution: c("caution")?, on_caution: c("on_caution")?, warning: c("warning")?, on_warning: c("on_warning")?,
            };
            Some((t.split('"').next()?.to_owned(), quoted(".makers"), th))
        })
        .collect()
});

pub fn theme(code: &str) -> Option<Theme> {
    THEMES.iter().find(|t| t.0 == code).map(|t| t.2)
}

/// The theme picked for every panel in the app, else the ship maker's.
fn theme_now(s: &Snapshot) -> Theme {
    let picked = crate::themes::CHOICES.lock().expect("themes").global.trim().to_ascii_uppercase();
    if let Some(t) = theme(&picked) {
        return t;
    }
    let maker = text(s, id::VEH_MAKER_CODE);
    let by_class = text(s, id::VEH_CLASS).starts_with("RSI_Zeus").then(|| theme("RSIZ")).flatten();
    by_class
        .or_else(|| (!maker.is_empty()).then(|| THEMES.iter().find(|t| t.1.split(' ').any(|m| m == maker)).map(|t| t.2)).flatten())
        .unwrap_or_else(|| theme("RSI").expect("a theme"))
}

// ---- Reading the snapshot ----------------------------------------------------------------------------

fn text(s: &Snapshot, f: u16) -> &str {
    match s.get(f) {
        Value::Str(t) => t,
        _ => "",
    }
}
fn num(s: &Snapshot, f: u16) -> Option<f32> {
    match s.get(f) {
        Value::F32(v) if v.is_finite() => Some(*v),
        _ => None,
    }
}
fn whole(s: &Snapshot, f: u16) -> i64 {
    match s.get(f) {
        Value::I32(v) => i64::from(*v),
        Value::U8(v) => i64::from(*v),
        Value::I64(v) => *v,
        _ => 0,
    }
}
fn is(s: &Snapshot, f: u16) -> bool {
    matches!(s.get(f), Value::Bool(true))
}
/// The parts of a "a|b|c" field; missing ones are empty.
fn parts<const N: usize>(t: &str) -> [&str; N] {
    let mut it = t.split('|');
    std::array::from_fn(|_| it.next().unwrap_or("").trim())
}

fn grouped(v: f64) -> String {
    let n = format!("{:.0}", v.abs());
    let mut o = String::new();
    for (i, c) in n.chars().enumerate() {
        if i > 0 && (n.len() - i) % 3 == 0 {
            o.push(',');
        }
        o.push(c);
    }
    if v < -0.5 { format!("-{o}") } else { o }
}
fn clock(s: f32) -> String {
    let s = s.max(0.0) as u32;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

// ---- What's on it --------------------------------------------------------------------------------------

/// The pages you pick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Fly,
    Radio,
    Songs,
    Nav,
    Trade,
    Tonight,
    Friends,
}

/// What it shows: a page, or what's happening.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    Page(Page),
    Missile,
    Quantum,
    Landing,
}

/// What a key does.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Nothing,
    Go(Page),
    /// The deck's own page instead of what's happening, until that's over.
    Leave,
    /// Which panel the left dial turns.
    Panel(usize),
    Press(&'static str, u16),
    Radio(String),
    Tell(PanelCmd),
    /// The chosen row of the list on the screen.
    Choose,
    Answer(bool),
    /// A quick message to your friends, or to the one picked.
    Say(&'static str),
    /// Which of the friends there are messages go to (again: to everybody).
    Friend(usize),
    ShareHere,
    /// The chosen place on tonight's plan.
    Plan,
    /// Hold to talk to the companion.
    Talk,
    Status,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Plain,
    /// On, or picked.
    On,
    Good,
    Caution,
    Danger,
    /// Nothing there now.
    Off,
    Solid(Rgb, Rgb),
}

#[derive(Clone, Debug, PartialEq)]
struct Key {
    icon: Option<&'static str>,
    logo: Option<usize>,
    big: String,
    label: String,
    sub: String,
    tone: Tone,
    act: Do,
}

fn key(icon: &'static str, label: &str, act: Do) -> Key {
    Key { icon: Some(icon), logo: None, big: String::new(), label: label.into(), sub: String::new(), tone: Tone::Plain, act }
}
fn blank() -> Key {
    Key { icon: None, tone: Tone::Off, ..key("", "", Do::Nothing) }
}
impl Key {
    fn tone(mut self, t: Tone) -> Key {
        self.tone = t;
        self
    }
    fn on(self, on: bool) -> Key {
        if on { self.tone(Tone::On) } else { self }
    }
    fn sub(mut self, s: &str) -> Key {
        self.sub = s.into();
        self
    }
    fn when(self, there: bool) -> Key {
        if there { self } else { Key { act: Do::Nothing, tone: Tone::Off, ..self } }
    }
}

fn icon_of(n: &str) -> Icon {
    match n {
        "nav" => icons::NAV, "radio" => icons::RADIO, "trade" => icons::TRADE, "panel" => icons::PANEL, "gear" => icons::GEAR, "light" => icons::LIGHT,
        "plan" => icons::PLAN, "alert" => icons::ALERT, "ship" => icons::SHIP, "mic" => icons::MIC, "ear" => icons::EAR, "think" => icons::THINK,
        "talk" => icons::RADIO, "star" => icons::STAR, "stop" => icons::STOP, "play" => icons::PLAY, "yes" => icons::YES, "no" => icons::NO, "near" => icons::NEAR,
        "back" => icons::BACK, "fuel" => icons::FUEL, "med" => icons::MED, "money" => icons::MONEY, "again" => icons::AGAIN, "friends" => icons::FRIENDS, "heart" => icons::HEART, "mute" => icons::MUTE,
        _ => icons::Q,
    }
}

/// What the deck itself keeps.
#[derive(Default)]
pub struct Ui {
    page: Page,
    /// Chosen row.
    row: usize,
    panel: usize,
    /// The friend messages go to; empty: everybody.
    friend: String,
    /// What's happening that you turned away from.
    left: Option<Show>,
}

/// Everything a page is drawn from.
pub struct Seen<'a> {
    pub s: &'a Snapshot,
    pub model: Option<&'a ShipModel>,
    /// Where its moving parts are.
    pub moved: Option<&'a (i32, Vec<[i16; 7]>)>,
    pub panels: [Option<(u64, String)>; 3],
    /// The companion: 0 off, 1 ready, 2 listening, 3 thinking, 4 speaking.
    pub nova: u8,
    /// "Are you sure?" about this.
    pub sure: Option<&'static str>,
    /// Her own keys for a decoy and noise.
    pub counter: [String; 2],
    pub eq: Vec<f32>,
    pub friends: crate::friends::Glance,
    pub art: Option<Arc<crate::planet::PlanetTex>>,
    /// Seconds, for what moves.
    pub t: f32,
    /// Seconds since the missile warning came on.
    pub warned: f32,
}

fn missile(s: &Snapshot) -> bool {
    matches!(s.get(id::ANN_MISL), Value::U8(3..=6))
}
fn jumping(s: &Snapshot) -> bool {
    matches!(s.get(id::QT_STATE), Value::U8(4)) || is(s, id::QT_JUMP)
}

impl Ui {
    /// What to show now.
    pub fn show(&mut self, s: &Snapshot) -> Show {
        let now = if missile(s) {
            Some(Show::Missile)
        } else if jumping(s) {
            Some(Show::Quantum)
        } else if is(s, id::APPR_ON) {
            Some(Show::Landing)
        } else {
            None
        };
        if now != self.left {
            self.left = None;
        }
        now.filter(|_| self.left.is_none()).unwrap_or(Show::Page(self.page))
    }

    fn keys(&self, show: Show, e: &Seen) -> Vec<Key> {
        let s = e.s;
        let nova = match e.nova {
            2 => key("ear", "Listening", Do::Talk).tone(Tone::On),
            3 => key("think", "Thinking", Do::Talk).tone(Tone::Caution),
            4 => key("talk", "Speaking", Do::Talk).tone(Tone::Good),
            n => key("mic", "Nova", Do::Talk).when(n > 0),
        };
        let nova = Key { label: if e.nova < 2 { crate::voice::CALL_NAME.lock().expect("name").clone() } else { nova.label.clone() }, ..nova };
        let nova = if nova.label.is_empty() { Key { label: "Talk".into(), ..nova } } else { nova };
        let [level, what, title] = parts::<3>(text(s, id::ALERT_0));
        let op: u8 = what.parse().unwrap_or(0);
        let alert = if title.is_empty() {
            key("alert", "All fine", Do::Nothing).tone(Tone::Off)
        } else {
            let act = match op {
                1..=3 => Do::Tell(PanelCmd::Alert(op)),
                _ => Do::Tell(PanelCmd::Alert(crate::alerts::fix::READ)),
            };
            let label = match op { 1 => "Shields on", 2 => "Go refuel", 3 => "Med bay", 4 => "On the way", _ => "Alert" };
            key("alert", label, act).sub(title).tone(if level == "2" { Tone::Danger } else { Tone::Caution })
        };
        let back = key("back", "Back", Do::Go(Page::Fly));
        let ship = is(s, id::VEH_PRESENT);
        let mut k = match show {
            Show::Page(Page::Fly) => {
                let panel = |i: usize, n: &str| key("panel", n, Do::Panel(i)).sub(e.panels[i].as_ref().map_or("", |p| p.1.as_str())).on(self.panel == i && e.panels[i].is_some()).when(e.panels[i].is_some());
                let gear = whole(s, id::GEAR);
                let lights = is(s, id::LIGHTS);
                vec![
                    key("nav", "Navigate", Do::Go(Page::Nav)),
                    key("radio", "Radio", Do::Go(Page::Radio)),
                    key("trade", "Trade", Do::Go(Page::Trade)),
                    // (As they stand on the desk. The center one is the first all the same.)
                    panel(1, "Left"),
                    panel(0, "Center"),
                    panel(2, "Right"),
                    key("gear", match gear { 2 => "Gear going", 3 => "Gear down", 4 => "Gear going", _ => "Gear up" }, Do::Press("v_toggle_landing_system", 0)).tone(match gear { 3 => Tone::Good, 2 | 4 => Tone::Caution, _ => Tone::Plain }).when(ship && gear != 0),
                    key("light", if lights { "Lights on" } else { "Lights off" }, Do::Press("v_lights", 0)).tone(if lights { Tone::Good } else { Tone::Plain }).when(ship),
                    key("plan", "Tonight", Do::Go(Page::Tonight)),
                    alert,
                    // (With friends, their page: the ship's status is a question to Nova away.)
                    if e.friends.groups.is_empty() { key("ship", "Status", Do::Status) } else { key("friends", "Friends", Do::Go(Page::Friends)).sub(&if e.friends.online.is_empty() { "nobody on".into() } else { format!("{} on", e.friends.online.len()) }) },
                    nova,
                ]
            }
            Show::Page(Page::Radio) => {
                let at = whole(s, id::RADIO_STATION_AT) as usize;
                let on = is(s, id::RADIO_ON);
                let mut v: Vec<Key> = (0..crate::stations::STATIONS.len().min(9))
                    .map(|i| Key { logo: Some(i), icon: None, ..key("", crate::stations::STATIONS[i].short, Do::Radio(format!("station_{i}"))) }.on(on && at == i))
                    .collect();
                v.resize(9, blank());
                let fav = whole(s, id::RADIO_FAV);
                v.push(key("star", if fav == 2 { "Following" } else { "Follow" }, Do::Radio("star".into())).tone(if fav == 2 { Tone::Good } else { Tone::Plain }).when(on && fav > 0));
                v.push(if on { key("stop", "Stop", Do::Radio("stop".into())) } else { key("play", "Play", Do::Radio("play".into())) });
                v.push(back);
                v
            }
            Show::Page(Page::Songs) => {
                let mut v = vec![blank(); 12];
                v[0] = key("yes", "Request it", Do::Choose).tone(Tone::On);
                v[1] = key("radio", "Stations", Do::Go(Page::Radio));
                v[9] = alert;
                v[10] = back;
                v[11] = nova;
                v
            }
            Show::Page(Page::Nav) => {
                let cat = whole(s, id::NAV_LIST_CAT) as i16;
                let c = |i: &'static str, l: &str, n: i16| key(i, l, Do::Tell(PanelCmd::Nav { op: 3, arg: n })).on(cat == n);
                vec![
                    c("near", "Near you", 0),
                    c("trade", "Shops", 8),
                    c("fuel", "Refuel", 11),
                    c("ship", "My ships", 13),
                    c("star", "Saved", 6),
                    c("med", "Medical", 10),
                    key("nav", "Set course", Do::Choose).tone(Tone::Caution),
                    key("no", "Clear", Do::Tell(PanelCmd::Nav { op: 5, arg: 0 })).when(!text(s, id::VG_ROUTE_TO).is_empty()),
                    key("panel", "On panel", Do::Nothing).when(e.panels[self.panel].is_some()),
                    alert,
                    back,
                    nova,
                ]
            }
            Show::Page(Page::Trade) => {
                let on = !text(s, id::RUN_STOP).is_empty();
                let mut v = vec![blank(); 12];
                v[0] = key("yes", "Start this", Do::Choose).tone(Tone::Caution).when(!on && !text(s, id::SYSR0).is_empty());
                v[1] = key("money", "Stop done", Do::Press("starscreen_run_done", 0)).when(on);
                v[2] = key("stop", "End run", Do::Press("starscreen_run_stop", 0)).when(on);
                v[3] = key("again", "New prices", Do::Tell(PanelCmd::TradeRefresh));
                v[4] = key("panel", "On panel", Do::Nothing).when(e.panels[self.panel].is_some());
                v[5] = key("nav", "Navigate", Do::Go(Page::Nav));
                v[9] = alert;
                v[10] = back;
                v[11] = nova;
                v
            }
            Show::Page(Page::Tonight) => {
                let n = plan_number(s, self.row);
                let mut v = vec![blank(); 12];
                v[0] = key("nav", "Set course", Do::Choose).tone(Tone::Caution).when(n.is_some());
                v[1] = key("yes", "Done", Do::Tell(PanelCmd::Nav { op: 21, arg: n.unwrap_or(0) })).when(n.is_some());
                v[2] = key("panel", "On panel", Do::Nothing).when(e.panels[self.panel].is_some());
                v[9] = alert;
                v[10] = back;
                v[11] = nova;
                v
            }
            Show::Page(Page::Friends) => {
                let f = &e.friends;
                let mut v: Vec<Key> = (0..3)
                    .map(|i| f.online.get(i).map_or_else(blank, |n| Key { icon: None, big: n.chars().take(1).collect::<String>().to_uppercase(), ..key("", n, Do::Friend(i)) }.tone(if *n == self.friend { Tone::On } else { Tone::Good })))
                    .collect();
                let some = !f.places.is_empty();
                v.push(key("nav", "On my way", Do::Say("On my way")));
                v.push(key("yes", "Ready", Do::Say("Ready")));
                v.push(key("friends", "Need a hand", Do::Say("Need a hand")));
                v.push(key("nav", "Set course", Do::Choose).tone(Tone::Caution).when(some));
                v.push(key("near", "Share here", Do::ShareHere));
                v.push(key("plan", "To Tonight", Do::Plan).when(some));
                v.push(key("alert", "Help!", Do::Say("Help!")).tone(Tone::Danger));
                v.push(back);
                v.push(nova);
                v
            }
            Show::Missile => {
                let red = Tone::Solid(0x4d0a06, 0xffffff);
                let mut v = vec![blank().tone(red); 12];
                for (i, n, f, a) in [(9, "Decoy", id::CM_DECOY, crate::missile::DECOY), (10, "Noise", id::CM_NOISE, crate::missile::NOISE)] {
                    let left = whole(s, f);
                    v[i] = Key { icon: None, big: e.counter[i - 9].clone(), ..key("", n, Do::Press(a, crate::missile::PRESS_MS)) }.sub(&format!("{} left", left.max(0))).tone(if left > 0 { Tone::Solid(0xffffff, 0x7a0f0a) } else { red });
                }
                v[11] = nova.tone(red);
                v[0] = key("back", "My page", Do::Leave).tone(red);
                v
            }
            Show::Quantum => vec![Key { act: Do::Leave, ..blank() }; 12],
            Show::Landing => {
                let gear = whole(s, id::GEAR);
                let lights = is(s, id::LIGHTS);
                let mut v = vec![blank(); 12];
                v[0] = key("gear", match gear { 3 => "Gear down", 2 | 4 => "Gear going", _ => "Gear is up" }, Do::Press("v_toggle_landing_system", 0)).tone(match gear { 3 => Tone::Good, 2 | 4 => Tone::Caution, _ => Tone::Danger }).when(gear != 0);
                v[1] = key("light", if lights { "Lights on" } else { "Lights off" }, Do::Press("v_lights", 0)).tone(if lights { Tone::Good } else { Tone::Plain });
                v[2] = key("back", "My page", Do::Leave);
                v[3] = key("radio", "Radio", Do::Go(Page::Radio));
                v[4] = key("nav", "Navigate", Do::Go(Page::Nav));
                v[5] = key("ship", "Status", Do::Status);
                v[9] = alert;
                v[11] = nova;
                v
            }
        };
        // The page on a panel: what the deck shows, bigger.
        for x in k.iter_mut().filter(|x| x.label == "On panel" && x.tone != Tone::Off) {
            x.act = Do::Panel(usize::MAX);
        }
        if e.sure.is_some() && show != Show::Missile {
            k[9] = key("yes", "Yes", Do::Answer(true)).tone(Tone::Solid(0x63e6a0, 0x0a2417));
            k[10] = key("no", "No", Do::Answer(false)).tone(Tone::Solid(0xa3150d, 0xffffff));
        }
        k
    }

    /// The left dial: turned by `n`, or pressed (`n` 0).
    fn left_dial(&mut self, show: Show, n: i32, s: &Snapshot, shared: usize) -> Do {
        let rows = match show {
            Show::Page(Page::Friends) => shared,
            Show::Page(Page::Nav) => whole(s, id::NAV_LIST_N) as usize,
            Show::Page(Page::Songs) => (0..8).filter(|i| !text(s, id::RADIO_PLAYED_0 + i).is_empty()).count(),
            Show::Page(Page::Trade) => (0..8).filter(|i| !text(s, id::SYSR0 + i).is_empty()).count(),
            Show::Page(Page::Tonight) => (0..8).filter(|i| !text(s, id::PLAN_ROW_0 + i).is_empty()).count(),
            Show::Page(Page::Radio) if n != 0 => {
                // Songs: only The People's Radio takes requests.
                if whole(s, id::RADIO_STATION_AT) == 0 && !text(s, id::RADIO_PLAYED_0).is_empty() {
                    (self.page, self.row) = (Page::Songs, 0);
                }
                return Do::Nothing;
            }
            _ => return Do::Nothing,
        };
        if n == 0 {
            return if rows > 0 { Do::Choose } else { Do::Nothing };
        }
        let to = self.row as i32 + n;
        // Past an end of the navigation list there's more of it.
        if show == Show::Page(Page::Nav) && (to < 0 || to >= rows as i32) && rows > 0 {
            self.row = if to < 0 { 0 } else { rows - 1 };
            return Do::Tell(PanelCmd::Nav { op: 10, arg: if to < 0 { to as i16 } else { (to - rows as i32 + 1) as i16 } });
        }
        self.row = to.clamp(0, rows.saturating_sub(1) as i32) as usize;
        Do::Nothing
    }

    /// What pressing the dial (or the key for it) on the chosen row does.
    fn choose(&self, show: Show, s: &Snapshot) -> Do {
        match show {
            Show::Page(Page::Friends) => Do::Choose,
            Show::Page(Page::Nav) => Do::Tell(PanelCmd::Nav { op: 2, arg: self.row as i16 }),
            Show::Page(Page::Songs) => Do::Radio(format!("ask_{}_{}", self.row, whole(s, id::RADIO_PLAYED_SEQ))),
            Show::Page(Page::Trade) if !text(s, id::RUN_STOP).is_empty() => Do::Nothing,
            Show::Page(Page::Trade) => Do::Press(RUNS[self.row.min(7)], 0),
            Show::Page(Page::Tonight) => plan_number(s, self.row).map_or(Do::Nothing, |n| Do::Tell(PanelCmd::Nav { op: 20, arg: n })),
            _ => Do::Nothing,
        }
    }
}

const RUNS: [&str; 8] = [
    "starscreen_run_sys0", "starscreen_run_sys1", "starscreen_run_sys2", "starscreen_run_sys3", "starscreen_run_sys4", "starscreen_run_sys5", "starscreen_run_sys6", "starscreen_run_sys7",
];

/// The stop in a row of tonight's plan, by its own number.
fn plan_number(s: &Snapshot, row: usize) -> Option<i16> {
    text(s, id::PLAN_ROW_0 + row.min(7) as u16).split('|').next()?.parse().ok()
}

/// The panels' pages the left dial goes through.
const PAGES: &[&str] = &["FLT", "SHIP", "CMBT", "SYS", "QT", "WPN", "IFCS", "OPS", "NAV", "MAP", "MSN", "RES", "TRADE", "RADIO", "ALERTS", "TIMERS", "LOOT", "VIT", "COMMS", "WING", "LOG", "PERF"];

fn turned(page: &str, n: i32) -> &'static str {
    let at = PAGES.iter().position(|p| *p == page).unwrap_or(0) as i32;
    PAGES[(at + n).rem_euclid(PAGES.len() as i32) as usize]
}

// ---- Drawing -------------------------------------------------------------------------------------------

/// A color that reads on `on`: itself if it does, else moved toward white or black until it does.
fn readable(c: Rgb, on: Rgb) -> Rgb {
    let to = if galleon::look::lightness(on) > 0.3 { 0 } else { 0xffffff };
    (0..=10).map(|i| mix(c, to, i as f32 / 10.0)).find(|c| contrast(*c, on) >= 4.5).unwrap_or(to)
}

static LOGOS: LazyLock<Vec<Canvas>> = LazyLock::new(|| {
    crate::stations::STATIONS
        .iter()
        .map(|s| {
            let mut c = Canvas::new(160, 160, 0);
            let mut d = jpeg_decoder::Decoder::new(s.logo);
            if let (Ok(px), Some(i)) = (d.decode(), d.info()) {
                c.picture(&px, i.width as usize, i.height as usize, 0, 0, 160, 160);
            }
            c
        })
        .collect()
});

fn draw_key(k: &Key, t: &Theme) -> Canvas {
    let mut c = Canvas::new(160, 160, 0);
    if let Some(l) = k.logo.and_then(|i| LOGOS.get(i)) {
        c = l.cut(0, 0, 160, 160);
        if k.tone == Tone::On {
            c.boxed(4.0, 4.0, 152.0, 152.0, 14.0, None, Some((0xffffff, 8.0)));
        }
        return c;
    }
    let (fill, ink, edge) = match k.tone {
        Tone::Plain => (t.panel, t.text, t.line),
        Tone::On => (t.accent, t.on_accent, t.accent),
        Tone::Good => (mix(t.panel, t.ok, 0.16), t.ok, t.ok),
        Tone::Caution => (mix(t.panel, t.caution, 0.16), t.caution, t.caution),
        Tone::Danger => (t.warning, t.on_warning, t.warning),
        Tone::Off => (mix(t.bg, 0, 0.4), mix(t.dim, t.bg, 0.45), mix(t.line, t.bg, 0.6)),
        Tone::Solid(f, i) => (f, i, mix(f, 0xffffff, 0.35)),
    };
    let ink = if k.tone == Tone::Off { ink } else { readable(ink, fill) };
    c.boxed(1.5, 1.5, 157.0, 157.0, 18.0, Some(fill), Some((edge, 3.0)));
    if k.label.is_empty() && k.big.is_empty() {
        return c;
    }
    let word = if matches!(k.tone, Tone::Good | Tone::Caution) { readable(t.text, fill) } else { ink };
    let two = !k.sub.is_empty();
    if k.label.is_empty() {
        // The number pad: nothing under it.
        c.text_in(&k.big, 80.0, if k.big.len() > 1 { 92.0 } else { 109.0 }, 136.0, 86.0, 24.0, true, ink, At::Middle);
        return c;
    }
    if let Some(i) = k.icon {
        c.icon(icon_of(i), 80.0, if two { 50.0 } else { 62.0 }, 72.0, ink);
    } else {
        c.text_in(&k.big, 80.0, if two { 74.0 } else { 88.0 }, 140.0, 62.0, 24.0, true, ink, At::Middle);
    }
    c.text_in(&k.label, 80.0, if two { 113.0 } else { 132.0 }, 142.0, 25.0, 19.0, true, word, At::Middle);
    if two {
        c.text_in(&k.sub, 80.0, 140.0, 142.0, 20.0, 17.0, true, ink, At::Middle);
    }
    c
}

/// A point of a moving part, where the part is now ([quaternion x 32767, offset x 64]).
fn placed(p: [f32; 3], part: Option<&[i16; 7]>) -> [f32; 3] {
    let Some(m) = part else { return p };
    let [x, y, z, w] = [0, 1, 2, 3].map(|i| f32::from(m[i]) / 32767.0);
    // v + 2w(q x v) + 2q x (q x v)
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let q = [x, y, z];
    let t = cross(q, p).map(|v| v * 2.0);
    let u = cross(q, t);
    [0, 1, 2].map(|i| p[i] + w * t[i] + u[i] + f32::from(m[4 + i]) / 64.0)
}

/// The ship, turning, in a box: lines, nearer ones brighter.
fn ship(c: &mut Canvas, m: &ShipModel, moved: Option<&(i32, Vec<[i16; 7]>)>, x: f32, y: f32, size: f32, t: f32, color: Rgb, bg: Rgb) {
    let (sy, cy) = (t * 0.35).sin_cos();
    let (sp, cp) = 0.42f32.sin_cos();
    let k = size / 2.0 / 140.0;
    let mut by: [Vec<[f32; 4]>; 4] = Default::default();
    // Gear, wings and the like where they are now, when these places belong to this very outline.
    let rig = m.rig.as_ref().filter(|r| r.rev == m.outline.rev && r.seg_part.len() == m.outline.segs.len());
    let moved = rig.zip(moved.filter(|p| p.0 == m.outline.rev));
    for (n, s) in m.outline.segs.iter().enumerate() {
        let part = moved.and_then(|(r, p)| p.1.get(usize::from(r.seg_part[n]).checked_sub(1)?));
        let p = |i: usize| {
            let [a, b, z] = placed([f32::from(s[i]), f32::from(s[i + 1]), f32::from(s[i + 2])], part);
            let (a, z) = (a * cy + z * sy, z * cy - a * sy);
            let (b, z) = (b * cp - z * sp, b * sp + z * cp);
            let f = 420.0 / (420.0 - z);
            (x + a * k * f, y - b * k * f, z)
        };
        let ((x1, y1, z1), (x2, y2, z2)) = (p(0), p(3));
        let near = (((z1 + z2) / 2.0 + 130.0) / 260.0 * 4.0).clamp(0.0, 3.0) as usize;
        by[near].push([x1, y1, x2, y2]);
    }
    for (i, l) in by.iter().enumerate() {
        c.lines(l, mix(bg, color, 0.32 + 0.22 * i as f32), 1.0, 1.5 + i as f32 * 0.2);
    }
}

fn bar(c: &mut Canvas, t: &Theme, x: f32, y: f32, w: f32, v: f32, color: Rgb) {
    c.boxed(x, y, w, 18.0, 5.0, Some(mix(t.panel, t.line, 0.5)), None);
    c.boxed(x, y, (w * v.clamp(0.0, 1.0)).max(6.0), 18.0, 5.0, Some(color), None);
}

/// Up to five rows round the chosen one: (left, right, dimmed).
fn list(c: &mut Canvas, t: &Theme, head: &str, rows: &[(String, String, bool)], at: usize, none: &str) {
    c.text_in(head, 28.0, 42.0, 664.0, 25.0, 19.0, false, t.dim, At::Left);
    if rows.is_empty() {
        c.text_in(none, 360.0, 210.0, 640.0, 32.0, 22.0, false, t.text, At::Middle);
        return;
    }
    let top = at.saturating_sub(2).min(rows.len().saturating_sub(5));
    for (i, (l, r, dim)) in rows.iter().enumerate().skip(top).take(5) {
        let y = 60.0 + (i - top) as f32 * 64.0;
        let on = i == at;
        c.boxed(18.0, y, 684.0, 57.0, 10.0, Some(if on { t.accent } else { t.panel }), None);
        let ink = readable(if on { t.on_accent } else if *dim { t.dim } else { t.text }, if on { t.accent } else { t.panel });
        let w = if r.is_empty() { 0.0 } else { c.text_in(r, 684.0, y + 39.0, 300.0, 30.0, 22.0, false, ink, At::Right) + 24.0 };
        c.text_in(l, 38.0, y + 39.0, 646.0 - w, 31.0, 24.0, on, ink, At::Left);
    }
}

fn speed(v: f32) -> (String, &'static str) {
    if v.abs() >= 2_997_924.0 { (format!("{:.2}", v / 299_792_458.0), "c") } else if v.abs() >= 10_000.0 { (grouped(f64::from(v) / 1000.0), "km/s") } else { (grouped(f64::from(v)), "m/s") }
}

/// The eight bits of a color, as the pastel equalizer goes: pink, white, light blue, violet.
fn pastel(f: f32) -> Rgb {
    const P: [Rgb; 4] = [0xffb6ce, 0xffffff, 0xadd8fa, 0xd6c8f6];
    let x = f.clamp(0.0, 0.999) * 3.0;
    mix(P[x as usize], P[x as usize + 1], x.fract())
}

fn pad_hint(pad: bool) -> &'static str {
    if pad { "Press left dial: StarScreen keys" } else { "Press left dial: number pad" }
}

/// The number pad without the game: the time.
fn idle_screen(t: &Theme) -> Canvas {
    let mut c = Canvas::new(720, 384, t.bg);
    c.text(&chrono::Local::now().format("%H:%M").to_string(), 360.0, 222.0, 120.0, true, t.text, At::Middle);
    c.text("Number pad", 360.0, 290.0, 30.0, false, t.dim, At::Middle);
    c
}

fn draw_screen(show: Show, ui: &Ui, e: &Seen, t: &Theme) -> Canvas {
    let s = e.s;
    let mut c = Canvas::new(720, 384, t.bg);
    match show {
        Show::Page(Page::Fly) => {
            if !is(s, id::VEH_PRESENT) {
                let place = [id::LOC_PLACE, id::LOC_BODY, id::LOC_SYSTEM].into_iter().map(|f| text(s, f)).find(|p| !p.is_empty()).unwrap_or("On foot");
                c.text_in(place, 360.0, 92.0, 660.0, 54.0, 30.0, true, t.text, At::Middle);
                for (i, (n, f)) in [("Health", id::HP), ("Oxygen", id::O2), ("Food", id::HUNGER), ("Water", id::THIRST)].into_iter().enumerate() {
                    let y = 158.0 + i as f32 * 52.0;
                    c.text(n, 90.0, y, 28.0, false, t.dim, At::Left);
                    if let Some(v) = num(s, f) {
                        bar(&mut c, t, 240.0, y - 18.0, 390.0, v, if v < 0.25 { t.warning } else if v < 0.5 { t.caution } else { t.ok });
                    } else {
                        c.text("--", 240.0, y, 28.0, false, t.dim, At::Left);
                    }
                }
                return c;
            }
            if let Some(m) = e.model {
                ship(&mut c, m, e.moved, 180.0, 188.0, 340.0, e.t, t.accent, t.bg);
            }
            c.text_in(text(s, id::VEH_NAME), 24.0, 366.0, 330.0, 23.0, 17.0, false, t.dim, At::Left);
            let (v, unit) = speed(num(s, id::SPEED).unwrap_or(0.0));
            let w = c.text(unit, 692.0, 96.0, 30.0, false, t.dim, At::Right);
            c.text(&v, 682.0 - w, 96.0, 84.0, true, t.text, At::Right);
            let rows = [("Shield", id::SHIELD_LEVEL, t.accent), ("Hull", id::HULL, t.ok), ("Fuel", id::H2_FUEL, t.accent), ("Quantum", id::QT_FUEL, t.accent)];
            for (i, (n, f, color)) in rows.into_iter().enumerate() {
                let y = 176.0 + i as f32 * 50.0;
                c.text(n, 392.0, y, 27.0, false, t.dim, At::Left);
                match num(s, f) {
                    Some(v) => bar(&mut c, t, 510.0, y - 18.0, 182.0, v, if v < 0.2 { t.warning } else if v < 0.35 { t.caution } else { color }),
                    None => {
                        c.text("--", 510.0, y, 27.0, false, t.dim, At::Left);
                    }
                }
            }
        }
        Show::Page(Page::Radio) => {
            let on = is(s, id::RADIO_ON);
            let at = whole(s, id::RADIO_STATION_AT) as usize;
            let logo = LOGOS.get(at);
            if let Some(a) = e.art.as_ref().filter(|_| on) {
                let a = a.pick(true);
                let px: Vec<u8> = a.px.iter().flat_map(|p| [(p >> 11) as u8 * 255 / 31, ((u32::from(p >> 5) & 63) * 255 / 63) as u8, ((u32::from(p & 31)) * 255 / 31) as u8]).collect();
                c.picture(&px, a.w as usize, a.h as usize, 24, 24, 160, 160);
            } else if let Some(l) = logo {
                let px: Vec<u8> = l.pixels().chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
                c.picture(&px, 160, 160, 24, 24, 160, 160);
            }
            c.text_in(text(s, id::RADIO_STATION), 206.0, 52.0, 490.0, 25.0, 19.0, true, readable(t.accent, t.bg), At::Left);
            let title = text(s, id::RADIO_TITLE);
            let (by, song) = title.split_once(" - ").unwrap_or(("", title));
            c.text_in(if on { song } else { "Radio is off" }, 206.0, 100.0, 490.0, 42.0, 26.0, true, t.text, At::Left);
            c.text_in(if on { by } else { "Press a station's key" }, 206.0, 142.0, 490.0, 32.0, 22.0, false, t.text, At::Left);
            let muted = crate::radio::MUTED.load(Ordering::Relaxed);
            let line = if muted { format!("Muted. {}", text(s, id::RADIO_FREQ)) } else { format!("{}   Volume {}%", text(s, id::RADIO_FREQ), crate::radio::VOLUME.load(Ordering::Relaxed)) };
            c.text_in(&line, 206.0, 180.0, 490.0, 24.0, 19.0, false, if muted { t.caution } else { t.dim }, At::Left);
            if on && !e.eq.is_empty() {
                let n = e.eq.len() as f32;
                for (i, v) in e.eq.iter().enumerate() {
                    let h = (v * 176.0).max(2.0);
                    let w = 720.0 / n;
                    c.rect(i as f32 * w, 384.0 - h, (w - 1.5).max(1.0), h, pastel(i as f32 / n));
                }
            }
        }
        Show::Page(Page::Songs) => {
            let rows: Vec<_> = (0..8)
                .map(|i| parts::<4>(text(s, id::RADIO_PLAYED_0 + i)))
                .filter(|p| !p[1].is_empty())
                .map(|p| {
                    let f: u8 = p[3].parse().unwrap_or(0);
                    (format!("{}, {}", p[1], p[2]), if f & 2 != 0 { "requested".into() } else { p[0].to_owned() }, f & 2 != 0)
                })
                .collect();
            let note = text(s, id::RADIO_NOTE);
            list(&mut c, t, if note.is_empty() { "Turn to choose, press to request it" } else { note }, &rows, ui.row, "Nothing played yet");
        }
        Show::Page(Page::Nav) => {
            let rows: Vec<_> = (0..8).map(|i| parts::<4>(text(s, id::NAV_LIST0 + i))).filter(|p| !p[0].is_empty()).map(|p| (p[0].to_owned(), p[1].to_owned(), p[3] == "2")).collect();
            let to = text(s, id::VG_ROUTE_TO);
            let head = if to.is_empty() { text(s, id::NAV_LIST_TITLE).to_owned() } else { format!("Course: {to}, {}", text(s, id::VG_ROUTE_DIST)) };
            list(&mut c, t, &head, &rows, ui.row, "Nothing here yet");
        }
        Show::Page(Page::Trade) => {
            let run = parts::<5>(text(s, id::RUN_STOP));
            if !run[0].is_empty() {
                c.text_in(&format!("Stop {} of {}", run[0], run[1]), 28.0, 42.0, 660.0, 25.0, 19.0, false, t.dim, At::Left);
                c.text_in(run[4], 28.0, 94.0, 664.0, 46.0, 28.0, true, t.text, At::Left);
                for i in 0..4u16 {
                    let [sb, what, scu, done, _] = parts::<5>(text(s, id::RUN_DO0 + i));
                    if what.is_empty() {
                        break;
                    }
                    let y = 116.0 + f32::from(i) * 58.0;
                    let finished = done == scu;
                    c.boxed(18.0, y, 684.0, 51.0, 10.0, Some(t.panel), None);
                    let w = c.text(&format!("{done} / {scu} SCU"), 684.0, y + 35.0, 28.0, false, readable(if finished { t.ok } else { t.text }, t.panel), At::Right);
                    c.text_in(&format!("{} {what}", if sb == "S" { "Sell" } else { "Buy" }), 38.0, y + 35.0, 620.0 - w, 29.0, 22.0, true, readable(t.text, t.panel), At::Left);
                }
                c.text(&format!("Made so far {} aUEC", grouped(run[2].parse().unwrap_or(0.0))), 28.0, 372.0, 24.0, false, t.dim, At::Left);
                return c;
            }
            let rows: Vec<_> = (0..8)
                .map(|i| parts::<6>(text(s, id::SYSR0 + i)))
                .filter(|p| !p[0].is_empty())
                .map(|p| (format!("{}: {}", p[1], p[0].replace('→', "to")), format!("{} aUEC", grouped(p[2].parse().unwrap_or(0.0))), false))
                .collect();
            let sys = text(s, id::SYSR_NAME);
            list(&mut c, t, &if sys.is_empty() { "Best runs".to_owned() } else { format!("Best runs in {sys}: turn to choose, press to start") }, &rows, ui.row, "No runs worked out yet");
        }
        Show::Page(Page::Tonight) => {
            let sum = parts::<8>(text(s, id::PLAN_SUM));
            let warn = text(s, id::PLAN_WARN);
            let head = if !warn.is_empty() { warn.to_owned() } else if sum[1].is_empty() { "Tonight".into() } else { format!("Tonight: {} of {} done, {} left, until {}", sum[2], sum[1], sum[3], sum[4]) };
            let rows: Vec<_> = (0..8)
                .map(|i| (parts::<6>(text(s, id::PLAN_ROW_0 + i)), text(s, id::PLAN_WHAT_0 + i)))
                .filter(|(p, _)| !p[5].is_empty())
                .map(|(p, what)| (if what.is_empty() { p[5].to_owned() } else { format!("{}, {}", p[5], what) }, if p[1] == "2" { "done".into() } else { p[3].to_owned() }, p[1] == "2"))
                .collect();
            list(&mut c, t, &head, &rows, ui.row, "Nothing planned. Add stops on a panel or by voice");
        }
        Show::Page(Page::Friends) => {
            let f = &e.friends;
            let head = if !f.last.is_empty() { f.last.clone() } else if !ui.friend.is_empty() && f.online.contains(&ui.friend) { format!("Messages go to {}", ui.friend) } else { format!("{}: {}", f.groups.join(", "), match f.online.len() { 0 => "nobody else on".into(), n => format!("{n} on") }) };
            let rows: Vec<_> = f.places.iter().map(|p| (format!("{}, {}", p.1, p.2), p.3.clone(), false)).collect();
            list(&mut c, t, &head, &rows, ui.row, "No places shared yet");
        }
        Show::Missile => {
            c = Canvas::new(720, 384, 0x5c0c08);
            let (x, y) = (178.0, 192.0);
            c.circle(x, y, 140.0, None, Some((0xffb3ab, 3.0)));
            c.circle(x, y, 82.0, None, Some((0xc9605a, 2.0)));
            c.poly(&[(x, y - 34.0), (x + 20.0, y + 24.0), (x, y + 10.0), (x - 20.0, y + 24.0)], Some(0xffffff), None);
            // Where hits come from. (The game doesn't say where a missile is.)
            let dirs = match s.get(id::THR_DIR) {
                Value::F32x4(v) if v.len() == 4 => v.clone(),
                _ => vec![0.0; 4],
            };
            for (d, (ax, ay)) in dirs.iter().zip([(0.0, -1.0), (0.0, 1.0), (-1.0, 0.0), (1.0, 0.0)]) {
                if *d > 0.05 {
                    let (px, py) = (x + ax * 112.0, y + ay * 112.0);
                    c.poly(&[(px - ax * 26.0, py - ay * 26.0), (px + ay * 26.0 + ax * 14.0, py + ax * 26.0 + ay * 14.0), (px - ay * 26.0 + ax * 14.0, py - ax * 26.0 + ay * 14.0)], Some(0xffd34d), None);
                }
            }
            let launched = matches!(s.get(id::ANN_MISL), Value::U8(5 | 6));
            c.text("MISSILE", 350.0, 84.0, 66.0, true, 0xffffff, At::Left);
            c.text(if launched { "It's coming" } else { "Somebody has a lock" }, 352.0, 126.0, 31.0, false, 0xffffff, At::Left);
            c.text("FOR", 352.0, 182.0, 24.0, false, 0xffd3cd, At::Left);
            c.text(&format!("{:.1} s", e.warned), 350.0, 262.0, 84.0, true, 0xffffff, At::Left);
            let (d, n) = (whole(s, id::CM_DECOY).max(0), whole(s, id::CM_NOISE).max(0));
            c.text_in(&if d + n == 0 { "No countermeasures left".to_owned() } else { format!("{d} decoys, {n} noise") }, 352.0, 330.0, 350.0, 30.0, 22.0, false, 0xffffff, At::Left);
        }
        Show::Quantum => {}
        Show::Landing => {
            // What it can know: the height, how fast it's coming down, and how fast it should.
            let h = num(s, id::RADAR_ALT).unwrap_or(0.0).max(0.0);
            let sink = -num(s, id::VSI).unwrap_or(0.0);
            let aim = num(s, id::APPR_TARGET_SINK).unwrap_or(3.0).max(0.5);
            let color = if sink > aim * 2.0 { t.warning } else if sink > aim * 1.3 { t.caution } else { t.ok };
            c.text("HEIGHT", 40.0, 58.0, 25.0, false, t.dim, At::Left);
            c.text(&format!("{} m", grouped(f64::from(h))), 38.0, 142.0, 88.0, true, t.text, At::Left);
            c.text("COMING DOWN AT", 40.0, 208.0, 25.0, false, t.dim, At::Left);
            c.text(&format!("{:.1} m/s", sink.max(0.0)), 38.0, 272.0, 62.0, true, readable(color, t.bg), At::Left);
            c.text(&format!("Aim for {aim:.1} m/s or less"), 40.0, 322.0, 27.0, false, t.text, At::Left);
            // The sink rate on a scale up to three times the aim.
            let (x, y, w, tall) = (560.0, 40.0, 70.0, 300.0);
            c.boxed(x, y, w, tall, 10.0, Some(t.panel), Some((t.line, 2.0)));
            let good = tall / 3.0;
            c.boxed(x + 4.0, y + 4.0, w - 8.0, good - 4.0, 8.0, Some(mix(t.panel, t.ok, 0.35)), None);
            let p = y + (sink / (aim * 3.0)).clamp(0.0, 1.0) * (tall - 12.0) + 6.0;
            c.poly(&[(x - 34.0, p - 18.0), (x - 6.0, p), (x - 34.0, p + 18.0)], Some(color), None);
            c.rect(x, p - 3.0, w, 6.0, color);
            if whole(s, id::GEAR) == 1 {
                c.text("Gear is up", 40.0, 366.0, 30.0, true, readable(t.warning, t.bg), At::Left);
            }
        }
    }
    if let Some(what) = e.sure.filter(|_| show != Show::Missile) {
        c.boxed(20.0, 96.0, 680.0, 192.0, 20.0, Some(0x0a1018), Some((0x63e6a0, 4.0)));
        c.text("Are you sure?", 360.0, 172.0, 52.0, true, 0xffffff, At::Middle);
        c.text_in(&capital(what), 360.0, 236.0, 640.0, 36.0, 24.0, false, 0xd5e2f0, At::Middle);
    }
    c
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// Where the keys are on the whole face, for a picture that runs across them. (To be measured on a real one.)
const KEY_AT: ([u32; 3], [u32; 4]) = ([56, 280, 504], [443, 652, 861, 1070]);

/// The quantum tunnel over the screen and all twelve keys.
fn tunnel(e: &Seen, colors: [Rgb; 3]) -> (Canvas, Vec<Canvas>) {
    let mut c = Canvas::new(720, 1280, 0x060d24);
    let (x, y) = (360.0, 470.0);
    for i in 0..70 {
        let f = i as f32 / 70.0;
        c.circle(x, y, 620.0 * (1.0 - f) + 30.0, Some(mix(0x060d24, colors[0], f * f * 0.75)), None);
    }
    let mut by: [Vec<[f32; 4]>; 3] = Default::default();
    // Each streak keeps its own angle and runs outward, over and over.
    let hash = |i: u32| {
        let mut h = i.wrapping_add(1).wrapping_mul(0x9e37_79b9);
        h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
        h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
        ((h ^ (h >> 16)) >> 8) as f32 / 16_777_216.0
    };
    for i in 0..380u32 {
        let a = hash(i) * std::f32::consts::TAU;
        let p = (hash(i + 1000) + e.t * (0.35 + hash(i + 2000) * 0.4)).fract();
        let r0 = 50.0 + p.powf(1.5) * 880.0;
        let r1 = r0 * (1.16 + p * 0.3);
        let (sn, cs) = a.sin_cos();
        by[(i % 3) as usize].push([x + r0 * cs, y + r0 * sn, x + r1 * cs, y + r1 * sn]);
    }
    for (l, color) in by.iter().zip([colors[0], colors[1], colors[2]]) {
        c.lines(l, color, 0.85, 4.0);
    }
    let keys = KEY_AT.1.iter().flat_map(|y| KEY_AT.0.iter().map(move |x| (*x, *y))).map(|(x, y)| c.cut(x, y, 160, 160)).collect();
    let mut s = c.cut(0, 0, 720, 384);
    let snap = e.s;
    s.boxed(170.0, 84.0, 380.0, 224.0, 24.0, Some(0x07122e), None);
    let jump = is(snap, id::QT_JUMP);
    let to = text(snap, id::QT_DEST);
    s.text_in(if to.is_empty() { if jump { "Jump point" } else { "Quantum" } } else { to }, 360.0, 130.0, 350.0, 34.0, 22.0, false, 0xffffff, At::Middle);
    match num(snap, id::QT_ETA).filter(|v| *v > 0.0) {
        Some(v) => s.text(&clock(v), 360.0, 222.0, 92.0, true, 0xffffff, At::Middle),
        None => s.text(if jump { "Inside" } else { "On the way" }, 360.0, 210.0, 56.0, true, 0xffffff, At::Middle),
    };
    if let Some(v) = num(snap, id::QT_SPEED).filter(|v| *v > 0.0) {
        let (v, u) = if v < 74_948_114.0 { (grouped(f64::from(v) / 1000.0), "km/s") } else { (format!("{:.2}", v / 299_792_458.0), "c") };
        s.text(&format!("{v} {u}"), 360.0, 280.0, 32.0, false, 0xd5e2f0, At::Middle);
    }
    (s, keys)
}

// ---- The keyboard's lights ------------------------------------------------------------------------------

/// Keys being pointed out ("which key is that?"), and until when.
pub static SHOW_KEY: Mutex<Option<(Vec<String>, Instant)>> = Mutex::new(None);

/// Lights these keys ("lalt+k") for a few seconds. False: the keyboard has none of them.
fn show_key(keys: &str) -> bool {
    let names: Vec<String> = keys.split('+').map(str::trim).filter(|k| proto::led(k).is_some()).map(str::to_owned).collect();
    if names.is_empty() {
        return false;
    }
    *SHOW_KEY.lock().expect("show key") = Some((names, Instant::now() + Duration::from_secs(8)));
    true
}

/// "What key raises the landing gear?": the action asked about, as a command says it.
fn asked_about(t: &str) -> Option<(&'static str, &'static str)> {
    let t: String = t.to_lowercase().replace('’', "'").chars().map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' }).collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    const LEADS: &[&str] = &[
        "what key do i press to", "which key do i press to", "what button do i press to", "which button do i press to", "what's the key to", "what is the key to", "what's the key for", "what is the key for",
        "what's the button for", "what is the button for", "where's the key for", "where is the key for", "show me the key for", "show me the key to", "show me the key that", "light up the key for", "what key is for", "which key is for",
        "what key is", "which key is", "what key", "which key", "what button", "which button",
    ];
    let at = LEADS.iter().find_map(|l| t.find(&format!("{l} ")).filter(|i| *i < 12).map(|i| i + l.len() + 1))?;
    let rest = t[at..].trim_start_matches("the ").to_owned();
    // "raises the gear" is asked for as "raise the gear".
    let (verb, more) = rest.split_once(' ').unwrap_or((&rest, ""));
    let plain = format!("{} {more}", verb.strip_suffix('s').unwrap_or(verb));
    [rest.clone(), plain, format!("{rest} on"), format!("toggle {rest}"), format!("{rest} down")].iter().find_map(|q| match crate::voice::command_by_text(q.trim(), "") {
        Some((p, crate::voice::Cmd::Action { action, .. })) => Some((p, action)),
        _ => None,
    })
}

/// A key as it's said: "lalt+k" is "Left Alt and K".
fn key_said(input: &str) -> String {
    let one = |k: &str| match k {
        "lalt" => "Left Alt".into(), "ralt" => "Right Alt".into(), "lctrl" => "Left Control".into(), "rctrl" => "Right Control".into(), "lshift" => "Left Shift".into(), "rshift" => "Right Shift".into(),
        "pgup" => "Page Up".into(), "pgdn" => "Page Down".into(), "lbracket" => "left bracket".into(), "rbracket" => "right bracket".into(), "capslock" => "Caps Lock".into(),
        k if k.len() <= 3 => k.to_uppercase(),
        k => capital(k),
    };
    input.split('+').map(|k| one(k.trim())).collect::<Vec<String>>().join(" and ")
}

/// The answer to "which key is that?", lighting it on the keyboard when StarScreen has the lights.
pub fn key_ask(t: &str) -> Option<String> {
    let (what, action) = asked_about(t)?;
    let input = crate::keybinds::keyboard(action, &crate::keybinds::default_key(action).unwrap_or_default());
    if input.is_empty() {
        return Some(format!("You've no key set for {what}."));
    }
    let lit = CONFIG.lock().expect("deck config").lights && show_key(&input);
    Some(format!("{} is {}.{}", capital(what), key_said(&input), if lit { " I've lit it for you." } else { "" }))
}

fn dimmed(c: Rgb, level: f32) -> [u8; 3] {
    bytes(mix(0, c, level))
}

/// All the keyboard's lights for this moment. `up`: seconds since the ship's power came on.
fn lights(s: &Snapshot, c: &Config, t: &Theme, at: f32, up: Option<f32>, point: Option<&[String]>) -> Frame {
    let base = color_of(&c.key_color).unwrap_or(t.accent);
    let level = f32::from(c.key_level) / 100.0;
    if let Some(names) = point {
        let mut f = [dimmed(base, level * 0.12); proto::LEDS];
        for i in names.iter().filter_map(|n| proto::led(n)) {
            f[i] = [255, 255, 255];
        }
        return f;
    }
    let mut f = [dimmed(base, level); proto::LEDS];
    // (Slow swells, nothing that flashes.)
    let swell = 0.65 + 0.35 * (at * 2.4).sin();
    let danger = missile(s) || matches!(s.get(id::THREAT_LEVEL), Value::U8(2));
    let bar = if danger {
        dimmed(0xff1a0c, swell)
    } else if jumping(s) {
        dimmed(0x2f6bff, swell)
    } else if is(s, id::VEH_PRESENT) && is(s, id::LANDED) {
        dimmed(0xffb52e, 0.8)
    } else {
        dimmed(base, 0.8)
    };
    f[proto::BAR].fill(bar);
    if danger {
        for (i, k) in f.iter_mut().enumerate().filter(|(i, _)| !proto::BAR.contains(i)) {
            let _ = i;
            *k = dimmed(0xff1a0c, level * 0.5 * swell);
        }
    }
    // Power up: a wave from the left, dark ahead of it.
    if let Some(u) = up.filter(|u| *u < SWEEP_S) {
        let w = galleon::trial::sweep(u / SWEEP_S);
        for (i, k) in f.iter_mut().enumerate() {
            let glow = w[i].iter().map(|x| u32::from(*x)).sum::<u32>();
            if glow == 0 {
                *k = [0; 3];
            } else {
                let bright = (f32::from(w[i][2]) / 255.0).clamp(0.0, 1.0);
                *k = bytes(mix(Rgb::from_be_bytes([0, k[0], k[1], k[2]]), 0xffffff, bright));
            }
        }
    }
    f
}

const SWEEP_S: f32 = 1.4;

// ---- Running it --------------------------------------------------------------------------------------------

static STOP: AtomicBool = AtomicBool::new(false);
/// How much of the keyboard is StarScreen's now: the deck, the lights, both.
static HELD: AtomicUsize = AtomicUsize::new(0);
/// The lights are StarScreen's: the power-up wave starts on them.
static LIT: AtomicBool = AtomicBool::new(false);

/// Gives the keyboard back before StarScreen closes (it doesn't take its lights back by itself).
pub fn let_go() {
    STOP.store(true, Ordering::SeqCst);
    let end = Instant::now() + Duration::from_millis(2500);
    while HELD.load(Ordering::SeqCst) > 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn start(published: watch::Receiver<Published>, actions: mpsc::Sender<ActionRequest>, shared: Shared) {
    // The deck and the lights each have a thread: taking the lights waits, and the deck mustn't.
    let p = published.clone();
    let _ = std::thread::Builder::new()
        .name("stream deck app".into())
        .spawn(move || crate::streamdeck::watch(crate::paths::data_dir(), || CONFIG.lock().expect("deck config").deck, || playing(&p)));
    let p = published.clone();
    let _ = std::thread::Builder::new().name("deck".into()).spawn(move || run_deck(p, actions, shared));
    let _ = std::thread::Builder::new().name("deck lights".into()).spawn(move || run_lights(published));
}

/// Tenths of a second until the power-up wave leaves the keyboard for the panels; 0 without its lights.
pub fn wake() -> u8 {
    if LIT.load(Ordering::Relaxed) { (SWEEP_S * 9.0) as u8 } else { 0 }
}

/// A second copy of this program that only waits: should StarScreen die with the keyboard's lights
/// (it would leave them as they were), the copy gives them back. Its input closes when we're gone.
struct Guard(std::process::Child);

pub const GUARD_FLAG: &str = "--keyboard-guard";

impl Guard {
    fn set() -> Option<Guard> {
        let mut c = std::process::Command::new(std::env::current_exe().ok()?);
        c.arg(GUARD_FLAG).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // no window
        c.spawn().map_err(|e| tracing::warn!("keyboard guard: {e}")).ok().map(Guard)
    }

    /// The lights are back: nothing for it to do.
    fn stand_down(mut self) {
        if let Some(mut i) = self.0.stdin.take() {
            let _ = std::io::Write::write_all(&mut i, b".");
        }
        let _ = self.0.wait();
    }
}

/// What the copy does: true when StarScreen left without saying the lights are back.
fn left_alone(mut from: impl std::io::Read) -> bool {
    let mut said = Vec::new();
    let _ = from.read_to_end(&mut said);
    said.is_empty()
}

pub fn guard() {
    if left_alone(std::io::stdin()) {
        let _ = galleon::usb::give_back();
    }
}

/// The number pad, as on a keyboard: what each key of the deck types (`keybinds::pad_key`).
const PAD: [u8; 12] = [7, 8, 9, 4, 5, 6, 1, 2, 3, 0, 10, 11];

fn pad_keys() -> Vec<Key> {
    PAD.iter().map(|n| Key { icon: None, big: match n { 10 => ".".into(), 11 => "Enter".into(), n => n.to_string() }, ..key("", "", Do::Nothing) }).collect()
}

/// The pad's keys that are down: let go of whatever happens to the deck.
#[derive(Default)]
struct Down([bool; 12]);
impl Down {
    fn set(&mut self, i: usize, down: bool) {
        if self.0[i] != down {
            self.0[i] = down;
            crate::keybinds::pad_key(PAD[i], down);
        }
    }
    fn let_go(&mut self) {
        (0..12).for_each(|i| self.set(i, false));
    }
}
impl Drop for Down {
    fn drop(&mut self) {
        self.let_go();
    }
}

/// StarScreen has the deck: while the game runs, and as a number pad all the time.
fn wanted(c: &Config, p: &watch::Receiver<Published>) -> bool {
    c.deck && (playing(p) || (c.numpad && !STOP.load(Ordering::SeqCst)))
}

fn playing(p: &watch::Receiver<Published>) -> bool {
    matches!(p.borrow().link, LinkState::Live | LinkState::Stale) && !STOP.load(Ordering::SeqCst)
}

fn note(deck: bool, line: String) {
    let mut s = STATUS.lock().expect("deck status");
    let at = if deck { &mut s.0 } else { &mut s.1 };
    if *at != line {
        tracing::info!("{}: {line}", if deck { "deck" } else { "keyboard lights" });
        *at = line;
    }
}

fn run_deck(p: watch::Receiver<Published>, actions: mpsc::Sender<ActionRequest>, shared: Shared) {
    loop {
        let c = CONFIG.lock().expect("deck config").clone();
        if !wanted(&c, &p) {
            note(true, if c.deck { "Waiting for Star Citizen".into() } else { "Off".into() });
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }
        if crate::streamdeck::IN_THE_WAY.load(Ordering::SeqCst) {
            note(true, "The Stream Deck app is open. Close it and StarScreen takes the deck.".into());
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }
        match galleon::usb::deck() {
            Ok(mut d) => {
                note(true, format!("On, firmware {}", d.firmware));
                HELD.fetch_add(1, Ordering::SeqCst);
                let r = hold_deck(&mut d, &p, &actions, &shared);
                d.release();
                crate::companion::DECK_TALK.store(false, Ordering::Relaxed);
                HELD.fetch_sub(1, Ordering::SeqCst);
                if let Err(e) = r {
                    // (Opened again in a moment, and drawn from scratch.)
                    note(true, capital(&e.to_string()));
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
            Err(e) => {
                note(true, capital(&e.to_string()));
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    }
}

fn hold_deck<P: galleon::device::Pipe>(d: &mut galleon::device::Deck<P>, p: &watch::Receiver<Published>, actions: &mpsc::Sender<ActionRequest>, shared: &Shared) -> galleon::device::Result<()> {
    let start = Instant::now();
    let mut ui = Ui::default();
    let mut keys: Vec<Option<(Key, Theme)>> = vec![None; 12];
    let mut rings = [None; 2];
    let mut screen: Vec<u8> = Vec::new();
    let mut bright = 0;
    let mut warned: Option<Instant> = None;
    let mut counter: (Option<Instant>, [String; 2]) = Default::default();
    let mut drawn = Instant::now() - Duration::from_secs(1);
    let mut moving = false;
    // The number pad: switched on, and whether it's what the keys are now.
    let (mut numpad, mut pad, mut down) = (false, false, Down::default());
    loop {
        let c = CONFIG.lock().expect("deck config").clone();
        if !wanted(&c, p) || crate::streamdeck::IN_THE_WAY.load(Ordering::Relaxed) {
            return Ok(());
        }
        if numpad != c.numpad {
            (numpad, pad) = (c.numpad, c.numpad);
        }
        let live = playing(p);
        // (Without the game there's nothing else for them to be.)
        pad |= numpad && !live;
        if !pad {
            down.let_go();
        }
        if bright != c.brightness {
            bright = c.brightness;
            d.brightness(bright)?;
        }
        let now = p.borrow().clone();
        let s = &*now.snap;
        warned = if missile(s) { warned.or(Some(Instant::now())) } else { None };
        // Her binds: read again now and then, they can change while the game runs.
        if counter.0.is_none_or(|t| t.elapsed() > Duration::from_secs(30)) {
            let k = |a, d| crate::keybinds::keyboard(a, d).to_uppercase();
            counter = (Some(Instant::now()), [k(crate::missile::DECOY, "h"), k(crate::missile::NOISE, "j")]);
        }
        let e = Seen {
            s,
            model: now.model.as_ref(),
            moved: now.parts.as_deref(),
            panels: shared.coord.lock().expect("coord").deck_panels(),
            nova: crate::companion::STATUS.lock().expect("companion").state,
            sure: crate::sure::SURE.lock().expect("sure").about_what(Instant::now()),
            counter: counter.1.clone(),
            eq: equalizer(),
            friends: crate::friends::glance(),
            art: crate::radio::ART.lock().expect("art").clone(),
            t: start.elapsed().as_secs_f32(),
            warned: warned.map_or(0.0, |t| t.elapsed().as_secs_f32()),
        };
        let show = ui.show(s);
        let t = theme_now(s);
        let k = if pad { pad_keys() } else { ui.keys(show, &e) };

        if show == Show::Quantum && e.sure.is_none() {
            // (Eight times a second: it mustn't cost the game anything, and a real deck took 14 at most
            // and stalled when it was given no rest.)
            let wait = Duration::from_millis(125).saturating_sub(drawn.elapsed());
            std::thread::sleep(wait);
            drawn = Instant::now();
            let (sc, ks) = tunnel(&e, if is(s, id::QT_THEME_COLORS) { [t.accent, t.text, t.ok] } else { [0x4c9dff, 0x8fe3f2, 0xc9b3ff] });
            d.screen(&sc.jpeg(80), true)?;
            if pad {
                // (The numbers stay.)
                for (i, x) in k.iter().enumerate() {
                    let want = Some((x.clone(), t));
                    if keys[i] != want {
                        d.key(i, &draw_key(x, &t).jpeg(90), false)?;
                        keys[i] = want;
                    }
                }
            } else {
                for (i, x) in ks.iter().enumerate() {
                    d.key(i, &x.jpeg(75), true)?;
                }
                keys.fill(None);
            }
            screen.clear();
            moving = true;
        } else {
            for (i, x) in k.iter().enumerate() {
                let want = Some((x.clone(), t));
                if keys[i] != want {
                    d.key(i, &draw_key(x, &t).jpeg(90), false)?;
                    keys[i] = want;
                }
            }
            // The ship turns and the music moves: seven times a second at most.
            let lively = matches!(show, Show::Page(Page::Fly | Page::Radio) | Show::Missile);
            if drawn.elapsed() >= Duration::from_millis(150) {
                drawn = Instant::now();
                let mut c = if live { draw_screen(show, &ui, &e, &t) } else { idle_screen(&t) };
                if live && numpad && show == Show::Page(Page::Fly) {
                    c.text_in(pad_hint(pad), 692.0, 366.0, 330.0, 23.0, 17.0, false, t.dim, At::Right);
                }
                let j = c.jpeg(85);
                if j != screen {
                    d.screen(&j, lively)?;
                    screen = j;
                    moving = lively;
                } else if moving {
                    // It has come to rest: the last picture is still waiting to be shown.
                    d.screen(&screen, false)?;
                    moving = false;
                }
            }
        }
        let want = [
            match show {
                Show::Missile => 0xff1a0c,
                Show::Quantum => 0x4c9dff,
                Show::Landing => t.ok,
                Show::Page(Page::Radio) => 0xffb6ce,
                Show::Page(_) => t.accent,
            },
            match show {
                Show::Missile => 0xff1a0c,
                Show::Quantum => 0xc9b3ff,
                _ if !is(s, id::RADIO_ON) => mix(0, t.dim, 0.25),
                _ if crate::radio::MUTED.load(Ordering::Relaxed) => t.caution,
                _ => 0xadd8fa,
            },
        ];
        for i in 0..2 {
            if rings[i] != Some(want[i]) {
                rings[i] = Some(want[i]);
                d.ring(i, [bytes(want[i]); proto::RING])?;
            }
        }

        for ev in d.poll(if moving { 5 } else { 40 })? {
            let act = match ev {
                Event::Key(i, on) if pad => {
                    down.set(i, on);
                    Do::Nothing
                }
                // The left dial, where it has nothing else to do: numbers, or StarScreen's keys.
                Event::Dial(0, true) if numpad && live && (pad || show == Show::Page(Page::Fly)) => {
                    pad = !pad;
                    Do::Nothing
                }
                Event::Key(i, true) => k[i].act.clone(),
                Event::Key(i, false) => {
                    if k[i].act == Do::Talk || crate::companion::DECK_TALK.load(Ordering::Relaxed) {
                        crate::companion::DECK_TALK.store(false, Ordering::Relaxed);
                    }
                    Do::Nothing
                }
                Event::Turn(0, n) => {
                    if matches!(show, Show::Page(Page::Fly) | Show::Landing) {
                        turn_panel(&e, ui.panel, i32::from(n), shared);
                        Do::Nothing
                    } else {
                        ui.left_dial(show, i32::from(n), s, e.friends.places.len())
                    }
                }
                Event::Dial(0, true) => ui.left_dial(show, 0, s, e.friends.places.len()),
                Event::Turn(_, n) => {
                    for _ in 0..n.unsigned_abs().min(5) {
                        crate::radio::nudge(&crate::paths::data_dir(), n > 0);
                    }
                    Do::Nothing
                }
                Event::Dial(_, true) => {
                    crate::radio::mute(!crate::radio::MUTED.load(Ordering::Relaxed) && crate::radio::PLAYING.load(Ordering::Relaxed));
                    Do::Nothing
                }
                Event::Dial(_, false) => Do::Nothing,
            };
            let act = if act == Do::Choose { ui.choose(show, s) } else { act };
            carry_out(act, &mut ui, show, &e, actions, shared);
        }
    }
}

/// Turns pages on the picked panel.
fn turn_panel(e: &Seen, which: usize, n: i32, shared: &Shared) {
    if let Some((id, page)) = e.panels.get(which).and_then(Option::as_ref) {
        shared.coord.lock().expect("coord").deck_page(*id, turned(page, n));
    }
}

fn carry_out(act: Do, ui: &mut Ui, show: Show, e: &Seen, actions: &mpsc::Sender<ActionRequest>, shared: &Shared) {
    let send = |action: String, hold_ms: u16| {
        let _ = actions.try_send(ActionRequest { panel: "deck".into(), action, hold_ms, reply: Box::new(|_| {}) });
    };
    match act {
        Do::Nothing => {}
        // (Only a friend's place gets here: the other lists have turned into what they do.)
        Do::Choose => {
            if let Some(p) = e.friends.places.get(ui.row) {
                crate::friends::lead(p.0);
            }
        }
        Do::Plan => {
            if let Some(p) = e.friends.places.get(ui.row) {
                // (As a panel's touch, so what came of it is said there.)
                crate::friends::TOUCHED.lock().expect("friends touched").push(format!("plan_{}", p.0));
            }
        }
        Do::Friend(i) => {
            let n = e.friends.online.get(i).cloned().unwrap_or_default();
            ui.friend = if n == ui.friend { String::new() } else { n };
        }
        Do::Say(t) => {
            // (Someone who has left can't be who it's for.)
            let to = if e.friends.online.contains(&ui.friend) { ui.friend.clone() } else { String::new() };
            crate::friends::say(&crate::paths::data_dir(), t, &to, &[]);
        }
        Do::ShareHere => {
            crate::friends::share_here(&crate::paths::data_dir(), "Meet here", "", crate::friends::tonight(), &[]);
        }
        Do::Go(p) => {
            if !matches!(show, Show::Page(_)) {
                ui.left = Some(show);
            }
            (ui.page, ui.row) = (p, 0);
            if p == Page::Nav {
                let _ = shared.cmds.send(PanelCmd::Nav { op: 7, arg: 0 });
            }
        }
        Do::Leave => ui.left = Some(show),
        // (The key "On panel".)
        Do::Panel(usize::MAX) => {
            let page = match ui.page {
                Page::Trade => "TRADE",
                Page::Radio | Page::Songs => "RADIO",
                Page::Friends => "WING",
                _ => "NAV",
            };
            if let Some((id, _)) = &e.panels[ui.panel] {
                shared.coord.lock().expect("coord").deck_page(*id, page);
            }
        }
        Do::Panel(i) => ui.panel = i,
        Do::Press(a, hold) => send(a.to_owned(), hold),
        Do::Radio(op) => send(format!("starscreen_radio_{op}"), 0),
        Do::Tell(c) => {
            if matches!(c, PanelCmd::Nav { op: 3, .. }) {
                ui.row = 0;
            }
            let _ = shared.cmds.send(c);
        }
        Do::Answer(y) => *crate::sure::PRESSED.lock().expect("sure") = Some(y),
        Do::Talk => crate::companion::DECK_TALK.store(true, Ordering::Relaxed),
        Do::Status => *crate::voice::SAY_LATER.lock().expect("say later") = Some(crate::voice::status_report(e.s)),
    }
}

/// The equalizer's bars now, 0 to 1 each, from the lowest: the bands when the panels show them, else
/// the loudness as it comes.
fn equalizer() -> Vec<f32> {
    let of = |t: &str| t.bytes().map(|b| f32::from(b.saturating_sub(b'0').min(63)) / 63.0).collect::<Vec<f32>>();
    if let Some(b) = crate::radio::eq_now() {
        return b.iter().flat_map(|t| of(t)).collect();
    }
    crate::radio::wave_now().and_then(|(_, w, _)| w.split_once(',').map(|(_, l)| of(l))).unwrap_or_default()
}

fn run_lights(p: watch::Receiver<Published>) {
    let start = Instant::now();
    let mut powered: Option<bool> = None;
    let mut up: Option<Instant> = None;
    loop {
        let c = CONFIG.lock().expect("deck config").clone();
        if !c.lights || !playing(&p) {
            note(false, if c.lights { "Waiting for Star Citizen".into() } else { "Off".into() });
            powered = None;
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }
        let mut l = match galleon::usb::lights() {
            Ok(l) => l,
            Err(e) => {
                note(false, capital(&e.to_string()));
                std::thread::sleep(Duration::from_secs(if e == galleon::device::Error::SomebodyElse { 60 } else { 10 }));
                continue;
            }
        };
        note(false, format!("On, firmware {}", l.firmware));
        HELD.fetch_add(1, Ordering::SeqCst);
        LIT.store(true, Ordering::Relaxed);
        let guard = Guard::set();
        let ended = loop {
            let c = CONFIG.lock().expect("deck config").clone();
            if !c.lights || !playing(&p) {
                break None;
            }
            let now = p.borrow().snap.clone();
            let on = is(&now, id::VEH_PRESENT) && crate::voice::ship_powered(&now) == Some(true);
            if on && powered == Some(false) {
                up = Some(Instant::now());
            }
            powered = Some(on);
            let point = {
                let mut g = SHOW_KEY.lock().expect("show key");
                if g.as_ref().is_some_and(|k| k.1 < Instant::now()) {
                    *g = None;
                }
                g.as_ref().map(|k| k.0.clone())
            };
            let f = lights(&now, &c, &theme_now(&now), start.elapsed().as_secs_f32(), up.map(|t| t.elapsed().as_secs_f32()), point.as_deref());
            match l.show(&f) {
                Ok(_) | Err(galleon::device::Error::NoAnswer | galleon::device::Error::Refused(_)) => {}
                Err(e) => break Some(e),
            }
            std::thread::sleep(Duration::from_millis(proto::FRAME_MS));
        };
        LIT.store(false, Ordering::Relaxed);
        let back = l.release();
        drop(l);
        // (Refused or unanswered: the guard has another try.)
        if let Some(g) = guard.filter(|_| back.is_ok() || ended == Some(galleon::device::Error::SomebodyElse)) {
            g.stand_down();
        }
        HELD.fetch_sub(1, Ordering::SeqCst);
        if let Some(e) = ended {
            note(false, capital(&e.to_string()));
            // (Given up on, it stays off a good while: nothing is worth a stuck keyboard.)
            std::thread::sleep(Duration::from_secs(if e == galleon::device::Error::GaveUp { 300 } else { 60 }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn txt(s: &str) -> Value {
        Value::Str(s.into())
    }

    fn flying() -> Snapshot {
        let mut s = Snapshot::empty();
        for (f, v) in [
            (id::VEH_PRESENT, Value::Bool(true)), (id::VEH_NAME, txt("Drake Cutlass Black")), (id::VEH_CLASS, txt("DRAK_Cutlass_Black")), (id::VEH_MAKER_CODE, txt("DRAK")),
            (id::SPEED, Value::F32(124.0)), (id::SHIELD_LEVEL, Value::F32(0.82)), (id::HULL, Value::F32(0.94)), (id::H2_FUEL, Value::F32(0.61)), (id::QT_FUEL, Value::F32(0.24)),
            (id::GEAR, Value::U8(1)), (id::LIGHTS, Value::Bool(true)), (id::ALERT_0, txt("1|2|Quantum fuel 24%")), (id::CM_DECOY, Value::I32(12)), (id::CM_NOISE, Value::I32(4)),
            (id::RADIO_ON, Value::Bool(true)), (id::RADIO_STATION, txt("Star Citizen Radio")), (id::RADIO_TITLE, txt("Foo Fighters - Learn To Fly")), (id::RADIO_FREQ, txt("Channel 2012.0")), (id::RADIO_STATION_AT, Value::U8(8)), (id::RADIO_FAV, Value::U8(1)),
            (id::NAV_LIST_N, Value::U8(5)), (id::NAV_LIST_TITLE, txt("Near you 1-8 of 112")), (id::NAV_LIST0, txt("Everus Harbor|1,204 km|Station|0")), (id::NAV_LIST0 + 1, txt("Seraphim Station|18.2 Gm|Station|0")), (id::NAV_LIST0 + 2, txt("Baijini Point|22.7 Gm|Station|1")), (id::NAV_LIST0 + 3, txt("Port Tressler|41.0 Gm|Station|0")), (id::NAV_LIST0 + 4, txt("Pyro Gateway|52.6 Gm|Station|0")),
            (id::SYSR_NAME, txt("Stanton")), (id::SYSR0, txt("Area18 → Lorville|Gold|184000|31|356000|46")), (id::SYSR0 + 1, txt("Everus Harbor → Orison|Medical Supplies|96000|24|240000|46")),
            (id::PLAN_SUM, txt("1|3|1|1 h 20 min|22:40|31|24|0|0|0|0")), (id::PLAN_ROW_0, txt("0|2|Q 4 min|21:10|10|Area18")), (id::PLAN_WHAT_0, txt("Sell Gold")), (id::PLAN_ROW_0 + 1, txt("1|1|Q 6 min|21:40|10|Everus Harbor")), (id::PLAN_WHAT_0 + 1, txt("Refuel")), (id::PLAN_ROW_0 + 2, txt("2|0|Q 9 min|22:05|30|Shubin SAL-2")),
            (id::RADIO_PLAYED_0, txt("14:36|Hotcaller|BlackLolita|1")), (id::RADIO_PLAYED_0 + 1, txt("14:32|Go!|Andromedik|2")), (id::RADIO_PLAYED_SEQ, Value::I32(7)),
        ] {
            s.put(f, v);
        }
        s
    }

    fn seen<'a>(s: &'a Snapshot, m: &'a ShipModel) -> Seen<'a> {
        Seen {
            s, model: Some(m), moved: None, panels: [Some((1, "FLT".into())), Some((2, "SHIP".into())), None], nova: 1, sure: None, counter: ["H".into(), "J".into()],
            eq: (0..128).map(|i| (0.2 + 0.7 * ((i as f32) * 0.09 + 0.6).sin().abs()) * (1.0 - i as f32 / 200.0)).collect(), friends: Default::default(), art: None, t: 1.8, warned: 2.4,
        }
    }

    #[test]
    fn themes_are_the_panels_own() {
        for (code, _) in crate::themes::CODES.iter().filter(|c| c.0 != "USER") {
            assert!(theme(code).is_some(), "{code}");
        }
        assert_eq!(theme("DRAK").unwrap().accent, 0xF2A65E);
        assert_eq!(theme_now(&flying()), theme("DRAK").unwrap());
        let mut s = flying();
        s.put(id::VEH_MAKER_CODE, txt("RSI"));
        s.put(id::VEH_CLASS, txt("RSI_Zeus_CL"));
        assert_eq!(theme_now(&s), theme("RSIZ").unwrap());
    }

    #[test]
    fn every_key_reads_in_every_theme() {
        for (code, _, t) in THEMES.iter() {
            for (fill, ink) in [(t.panel, t.text), (t.accent, t.on_accent), (t.warning, t.on_warning), (mix(t.panel, t.ok, 0.16), t.ok), (mix(t.panel, t.caution, 0.16), t.caution)] {
                assert!(contrast(readable(ink, fill), fill) >= 4.5, "{code}");
            }
            assert!(contrast(t.text, t.bg) >= 4.5 && contrast(t.dim, t.bg) >= 3.0, "{code}");
        }
    }

    #[test]
    fn what_shows_when() {
        let mut ui = Ui::default();
        let mut s = flying();
        assert_eq!(ui.show(&s), Show::Page(Page::Fly));
        s.put(id::APPR_ON, Value::Bool(true));
        assert_eq!(ui.show(&s), Show::Landing);
        // Turned away from, it stays away until it's over.
        ui.left = Some(Show::Landing);
        assert_eq!(ui.show(&s), Show::Page(Page::Fly));
        s.put(id::ANN_MISL, Value::U8(5));
        assert_eq!(ui.show(&s), Show::Missile, "a missile comes before all");
        s.put(id::ANN_MISL, Value::U8(2));
        s.put(id::APPR_ON, Value::Bool(false));
        s.put(id::QT_STATE, Value::U8(4));
        assert_eq!(ui.show(&s), Show::Quantum);
    }

    #[test]
    fn moving_parts() {
        // A quarter turn about Y, then up by 2.
        let h = (std::f32::consts::FRAC_1_SQRT_2 * 32767.0) as i16;
        let p = placed([10.0, 0.0, 0.0], Some(&[0, h, 0, h, 0, 128, 0]));
        assert!((p[0]).abs() < 0.01 && (p[1] - 2.0).abs() < 0.01 && (p[2] + 10.0).abs() < 0.01, "{p:?}");
        assert_eq!(placed([1.0, 2.0, 3.0], None), [1.0, 2.0, 3.0]);
    }

    #[test]
    fn the_guard_only_steps_in_when_nobody_said_anything() {
        assert!(left_alone(&b""[..]));
        assert!(!left_alone(&b"."[..]));
    }

    #[test]
    fn dials_and_lists() {
        let s = flying();
        let mut ui = Ui { page: Page::Nav, ..Default::default() };
        let nav = Show::Page(Page::Nav);
        assert_eq!(ui.left_dial(nav, 2, &s, 0), Do::Nothing);
        assert_eq!(ui.choose(nav, &s), Do::Tell(PanelCmd::Nav { op: 2, arg: 2 }));
        assert_eq!(ui.left_dial(nav, 4, &s, 0), Do::Tell(PanelCmd::Nav { op: 10, arg: 2 }), "there's more past the end");
        assert_eq!(ui.row, 4);
        // Songs are The People's Radio's only.
        let radio = Show::Page(Page::Radio);
        ui.page = Page::Radio;
        ui.left_dial(radio, 1, &s, 0);
        assert_eq!(ui.page, Page::Radio);
        let mut tpr = flying();
        tpr.put(id::RADIO_STATION_AT, Value::U8(0));
        ui.left_dial(radio, 1, &tpr, 0);
        assert_eq!(ui.page, Page::Songs);
        ui.left_dial(Show::Page(Page::Songs), 9, &tpr, 0);
        assert_eq!(ui.choose(Show::Page(Page::Songs), &tpr), Do::Radio("ask_1_7".into()));
        // The plan's stops go by their own number.
        ui.row = 2;
        assert_eq!(ui.choose(Show::Page(Page::Tonight), &s), Do::Tell(PanelCmd::Nav { op: 20, arg: 2 }));
        assert_eq!((turned("FLT", -1), turned("PERF", 1), turned("SHIP", 2)), ("PERF", "FLT", "SYS"));
    }

    #[test]
    fn are_you_sure() {
        let s = flying();
        let m = crate::shipmodel::generic_model();
        let ui = Ui::default();
        let mut e = seen(&s, &m);
        e.sure = Some("eject");
        let k = ui.keys(Show::Page(Page::Fly), &e);
        assert_eq!((&k[9].act, &k[10].act), (&Do::Answer(true), &Do::Answer(false)));
        // With a missile those two keys are the decoy and the noise.
        let k = ui.keys(Show::Missile, &e);
        assert_eq!(k[9].act, Do::Press(crate::missile::DECOY, crate::missile::PRESS_MS));
        assert_eq!((k[9].big.as_str(), k[9].sub.as_str()), ("H", "12 left"));
    }

    #[test]
    fn a_key_for_what_is_wrong() {
        let mut s = flying();
        let m = crate::shipmodel::generic_model();
        let k = Ui::default().keys(Show::Page(Page::Fly), &seen(&s, &m));
        assert_eq!((k[9].label.as_str(), &k[9].act), ("Go refuel", &Do::Tell(PanelCmd::Alert(2))));
        s.put(id::ALERT_0, Value::Absent);
        let k = Ui::default().keys(Show::Page(Page::Fly), &seen(&s, &m));
        assert_eq!(k[9].act, Do::Nothing);
    }

    #[test]
    fn which_key_is_that() {
        for q in ["What key raises the landing gear?", "Nova, which key do I press to raise the gear?", "what's the key for the landing gear", "Show me the key that lowers the landing gear"] {
            assert_eq!(asked_about(q).map(|a| a.1), Some("v_toggle_landing_system"), "{q}");
        }
        assert_eq!(asked_about("which key is for the lights").map(|a| a.1), Some("v_lights"));
        for q in ["what's the key to a good trade", "raise the landing gear", "which ship is best"] {
            assert_eq!(asked_about(q), None, "{q}");
        }
        assert_eq!((key_said("lalt+k"), key_said("n"), key_said("f5")), ("Left Alt and K".into(), "N".into(), "F5".into()));
    }

    #[test]
    fn the_mood_of_the_lights() {
        let c = Config { key_color: "#204060".into(), key_level: 50, ..Default::default() };
        let t = theme("DRAK").unwrap();
        let mut s = flying();
        let f = lights(&s, &c, &t, 0.0, None, None);
        assert_eq!(f[4], [16, 32, 48]);
        s.put(id::LANDED, Value::Bool(true));
        let gold = lights(&s, &c, &t, 0.0, None, None)[139];
        assert!(gold[0] > gold[1] && gold[1] > gold[2]);
        s.put(id::ANN_MISL, Value::U8(5));
        let red = lights(&s, &c, &t, 0.0, None, None)[139];
        assert!(red[0] > 100 && red[1] < 30);
        // Pointed out: that key alone is white.
        let f = lights(&s, &c, &t, 0.0, None, Some(&["n".into()]));
        assert_eq!(f.iter().filter(|x| **x == [255; 3]).count(), 1);
        // The wave: lit behind it, dark ahead.
        let f = lights(&flying(), &c, &t, 0.0, Some(0.7), None);
        assert!(f[proto::led("a").unwrap()] != [0; 3] && f[proto::led("pgup").unwrap()] == [0; 3]);
    }

    /// A deck that takes everything, with these reports to give.
    struct Desk {
        reports: std::collections::VecDeque<Vec<u8>>,
        pictures: Arc<Mutex<std::collections::HashMap<u8, usize>>>,
    }
    impl galleon::device::Pipe for Desk {
        fn write(&mut self, r: &[u8]) -> galleon::device::Result<()> {
            if (r[1] == 7 && r[3] == 1) || (r[1] == 12 && r[10] == 1) {
                *self.pictures.lock().unwrap().entry(if r[1] == 7 { r[2] } else { 99 }).or_default() += 1;
            }
            Ok(())
        }
        fn feature(&mut self, _: &[u8]) -> galleon::device::Result<()> {
            Ok(())
        }
        fn get_feature(&mut self, _: &mut [u8]) -> galleon::device::Result<usize> {
            Ok(0)
        }
        fn read(&mut self, r: &mut [u8], _: i32) -> galleon::device::Result<usize> {
            let Some(x) = self.reports.pop_front() else { return Err(galleon::device::Error::Usb("unplugged".into())) };
            r[..x.len()].copy_from_slice(&x);
            Ok(x.len())
        }
        fn sleep(&mut self, _: u64) {}
    }

    #[test]
    fn keys_reach_the_game_and_the_app() {
        crate::streamdeck::IN_THE_WAY.store(false, Ordering::SeqCst);
        let press = |k: usize, on: u8| {
            let mut r = vec![1, 0, 12, 0];
            r.extend((0..12).map(|i| if i == k { on } else { 0 }));
            r
        };
        let turn = |n: i8| vec![1, 3, 3, 0, 1, n as u8, 0];
        let pictures = Arc::new(Mutex::new(std::collections::HashMap::new()));
        // Lights; Navigate; two down; the dial pressed; back; hold and let go of Nova; the deck is pulled out.
        let reports = [press(7, 1), press(7, 0), press(0, 1), press(0, 0), turn(2), vec![1, 3, 3, 0, 0, 1, 0], vec![1, 3, 3, 0, 0, 0, 0], press(10, 1), press(10, 0), press(9, 1), press(9, 0), press(11, 1), press(11, 0)];
        let mut d = galleon::device::Deck::new(Desk { reports: reports.into(), pictures: pictures.clone() }).unwrap();
        CONFIG.lock().unwrap().deck = true;
        let mut now = Published::initial();
        (now.snap, now.link) = (Arc::new(flying()), LinkState::Live);
        let (_keep, p) = watch::channel(now);
        let (tx, mut rx) = mpsc::channel(8);
        let (cmds, mut told) = mpsc::unbounded_channel();
        let shared = Shared { coord: Default::default(), cmds, updater: crate::update::Updater::new("", "") };
        assert!(hold_deck(&mut d, &p, &tx, &shared).is_err());
        let a = rx.try_recv().expect("the lights");
        assert_eq!((a.panel.as_str(), a.action.as_str()), ("deck", "v_lights"));
        assert!(rx.try_recv().is_err());
        let mut got = vec![];
        while let Ok(c) = told.try_recv() {
            got.push(c);
        }
        assert_eq!(got, [PanelCmd::Nav { op: 7, arg: 0 }, PanelCmd::Nav { op: 2, arg: 2 }, PanelCmd::Alert(2)]);
        assert!(!crate::companion::DECK_TALK.load(Ordering::Relaxed), "let go");
        let n = pictures.lock().unwrap();
        assert!((0..12).all(|k| n[&k] >= 2) && n[&99] >= 1, "each shown: {n:?}");
    }

    /// With the number pad on, a key types and nothing reaches the game's actions, until the left dial
    /// is pressed.
    #[test]
    fn the_number_pad() {
        assert_eq!(PAD.iter().collect::<std::collections::HashSet<_>>().len(), 12);
        let k = pad_keys();
        assert!(k.iter().all(|k| k.act == Do::Nothing));
        assert_eq!((k[0].big.as_str(), k[9].big.as_str(), k[11].big.as_str()), ("7", "0", "Enter"));
        let (_keep, p) = watch::channel(Published::initial());
        let c = |deck, numpad| Config { deck, numpad, ..Config::default() };
        // No game yet: only the number pad wants the deck.
        assert!(wanted(&c(true, true), &p) && !wanted(&c(true, false), &p) && !wanted(&c(false, true), &p));
        let mut d = Down::default();
        d.set(3, true);
        d.let_go();
        assert_eq!(d.0, [false; 12]);
        // The panels' keys, as they stand on the desk.
        let m = crate::shipmodel::generic_model();
        let s = flying();
        let k = Ui::default().keys(Show::Page(Page::Fly), &seen(&s, &m));
        assert_eq!([&k[3], &k[4], &k[5]].map(|k| k.label.as_str()), ["Left", "Center", "Right"]);
        assert_eq!((k[4].act.clone(), k[3].act.clone()), (Do::Panel(0), Do::Panel(1)));
    }

    /// Pictures of every page, to look at: `STARSCREEN_DECK=dir cargo test deck_pictures -- --ignored`
    #[test]
    #[ignore]
    fn deck_pictures() {
        let dir = PathBuf::from(std::env::var("STARSCREEN_DECK").expect("STARSCREEN_DECK"));
        std::fs::create_dir_all(&dir).unwrap();
        let m = crate::shipmodel::generic_model();
        let mut landing = flying();
        for (f, v) in [(id::RADAR_ALT, Value::F32(42.0)), (id::VSI, Value::F32(-3.1)), (id::APPR_TARGET_SINK, Value::F32(3.5)), (id::GEAR, Value::U8(3))] {
            landing.put(f, v);
        }
        let mut hit = flying();
        hit.put(id::ANN_MISL, Value::U8(5));
        hit.put(id::THR_DIR, Value::F32x4(vec![0.0, 0.8, 0.0, 0.4]));
        let mut foot = flying();
        for (f, v) in [(id::VEH_PRESENT, Value::Bool(false)), (id::LOC_PLACE, txt("Levski")), (id::HP, Value::F32(1.0)), (id::O2, Value::F32(0.97)), (id::HUNGER, Value::F32(0.42)), (id::THIRST, Value::F32(0.2)), (id::ALERT_0, Value::Absent)] {
            foot.put(f, v);
        }
        let fly = flying();
        let mut run = flying();
        run.put(id::RUN_STOP, txt("1|2|0|0|Area18"));
        run.put(id::RUN_DO0, txt("B|Gold|46|16|1x32"));
        let all: Vec<(&str, Show, Page, &Snapshot, Option<&'static str>)> = vec![
            ("fly", Show::Page(Page::Fly), Page::Fly, &fly, None), ("foot", Show::Page(Page::Fly), Page::Fly, &foot, None), ("radio", Show::Page(Page::Radio), Page::Radio, &fly, None),
            ("songs", Show::Page(Page::Songs), Page::Songs, &fly, None), ("nav", Show::Page(Page::Nav), Page::Nav, &fly, None), ("trade", Show::Page(Page::Trade), Page::Trade, &fly, None), ("run", Show::Page(Page::Trade), Page::Trade, &run, None),
            ("friends", Show::Page(Page::Friends), Page::Friends, &fly, None), ("tonight", Show::Page(Page::Tonight), Page::Tonight, &fly, None), ("missile", Show::Missile, Page::Fly, &hit, None), ("landing", Show::Landing, Page::Fly, &landing, None), ("sure", Show::Page(Page::Fly), Page::Fly, &fly, Some("eject")),
        ];
        let png = |name: String, c: &Canvas| {
            let (w, h) = c.size();
            let f = std::fs::File::create(dir.join(name)).unwrap();
            let mut e = png::Encoder::new(f, w, h);
            e.set_color(png::ColorType::Rgba);
            e.write_header().unwrap().write_image_data(c.pixels()).unwrap();
        };
        for (n, show, page, s, sure) in all {
            let ui = Ui { page, row: 1, ..Default::default() };
            let mut e = seen(s, &m);
            e.sure = sure;
            e.friends = crate::friends::Glance {
                groups: vec!["Red Wing".into()], online: vec!["Mags".into(), "Ronin_77".into(), "Vexa".into()], last: String::new(),
                places: [("Good Quantainium", "Lyria. From Vexa", "3 h left"), ("Meet here at 21:00", "Everus Harbor. From Ronin_77", "8 h left"), ("Pirates about", "Yela. From Mags", "50 min left")].iter().enumerate().map(|(i, p)| (i as i64, p.0.into(), p.1.into(), p.2.into())).collect(),
            };
            let t = theme_now(s);
            png(format!("{n}-screen.png"), &draw_screen(show, &ui, &e, &t));
            if n == "fly" {
                let mut c = draw_screen(show, &ui, &e, &t);
                c.text_in(pad_hint(true), 692.0, 366.0, 330.0, 23.0, 17.0, false, t.dim, At::Right);
                png("pad-screen.png".into(), &c);
                png("idle-screen.png".into(), &idle_screen(&t));
                for (i, k) in pad_keys().iter().enumerate() {
                    png(format!("pad-{i}.png"), &draw_key(k, &t));
                    png(format!("idle-{i}.png"), &draw_key(k, &t));
                }
            }
            for (i, k) in ui.keys(show, &e).iter().enumerate() {
                png(format!("{n}-{i}.png"), &draw_key(k, &t));
            }
        }
        let mut q = flying();
        for (f, v) in [(id::QT_STATE, Value::U8(4)), (id::QT_DEST, txt("Baijini Point")), (id::QT_ETA, Value::F32(161.0)), (id::QT_SPEED, Value::F32(5.4e7))] {
            q.put(f, v);
        }
        let t0 = Instant::now();
        let (s, k) = tunnel(&seen(&q, &m), [0x4c9dff, 0x8fe3f2, 0xc9b3ff]);
        let drawn = t0.elapsed();
        let bytes: usize = s.jpeg(80).len() + k.iter().map(|k| k.jpeg(75).len()).sum::<usize>();
        println!("tunnel: drawn {drawn:?}, with JPEGs {:?}, {bytes} bytes", t0.elapsed());
        png("quantum-screen.png".into(), &s);
        for (i, k) in k.iter().enumerate() {
            png(format!("quantum-{i}.png"), k);
        }
    }
}
