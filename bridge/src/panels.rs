//! Panel links: finds StarScreen panels on COM ports and runs one session per panel.
//!
//! Discovery is listen-only: the bridge opens a candidate port, waits for a HELLO, and closes the
//! port again if none comes. It never writes to a port that hasn't identified itself as a panel,
//! so other serial devices (radios, flight controllers) aren't disturbed beyond a short open.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Picture kinds: 0 globe, 1 close-up, 2 where you are, 3 places, 4 hologram, 5 body, 6 cover,
/// 7 an item, 8 your theme's boot logo, 15 the radio stations' logos,
/// 16 your portrait.
pub const PICS: usize = 17;

use tokio::sync::{mpsc, watch};

use crate::fields_gen::FIELDS;
use crate::snapshot::{index_of, Snapshot};
use crate::wire::{self, FromPanel, LinkState, Value};

/// A connected panel, for the app's window.
#[derive(Clone, Debug, serde::Serialize)]
pub struct PanelInfo {
    pub port: String,
    pub name: String,
    pub kind: u8,
    pub fw: String,
    pub board: String,
    /// Where it sits in a panel wall: 0 none, 1 left, 2 centre, 3 right, 4 overhead, 5 low.
    pub place: u8,
    /// Its theme setting: 0 AUTO, else the theme's index + 1 (themes::CODES); 255 not told yet.
    pub theme: u8,
}

/// Places the app set for panels (by port), waiting to be sent to them.
pub static PLACE_SET: std::sync::LazyLock<Mutex<std::collections::HashMap<String, u8>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

/// Themes the app set for panels (by port), waiting to be sent to them.
pub static THEME_SET: std::sync::LazyLock<Mutex<std::collections::HashMap<String, u8>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

/// Sends each connected panel the theme the app now wants for it.
pub fn apply_themes() {
    let panels = PANELS.lock().expect("panels").clone();
    let mut set = THEME_SET.lock().expect("themes");
    for (port, p) in panels {
        if let Some(w) = crate::themes::wanted_now(&p.name).filter(|w| *w != p.theme) {
            set.insert(port, w);
        }
    }
}

/// The panels connected now, by port.
pub static PANELS: std::sync::LazyLock<Mutex<std::collections::BTreeMap<String, PanelInfo>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::BTreeMap::new()));

/// Ports the app is flashing: sessions on them close, and discovery leaves them alone.
pub static HELD: std::sync::LazyLock<Mutex<HashSet<String>>> = std::sync::LazyLock::new(|| Mutex::new(HashSet::new()));

pub fn held(port: &str) -> bool {
    HELD.lock().expect("held").contains(port)
}

/// What the bridge publishes to every panel session.
#[derive(Clone)]
pub struct Published {
    pub snap: Arc<Snapshot>,
    pub link: LinkState,
    /// Increases by one per game event; `events` holds the most recent ones with their numbers.
    pub event_seq: u64,
    pub events: Vec<(u64, u8)>,
    /// The model of the ship flown (outline and solid faces), for the hologram; None without a vehicle.
    pub model: Option<crate::shipmodel::ShipModel>,
    /// The target's outline, when there's a target.
    pub target: Option<Arc<crate::shipmodel::Outline>>,
    /// The player is dead: a panel that joins now shows KIA too.
    pub dead: bool,
    /// Pictures of the body the player is on, from their PlanetFab maps: the globe and the close-up.
    pub planet: [Option<Arc<crate::planet::PlanetTex>>; PICS],
    /// Where the ship's moving parts are now (rev of the outline they belong to, transforms).
    pub parts: Option<Arc<(i32, Vec<[i16; 7]>)>>,
}

impl Published {
    pub fn initial() -> Self {
        Self { snap: Arc::new(Snapshot::empty()), link: LinkState::NoGame, event_seq: 0, events: Vec::new(), model: None, target: None, dead: false, planet: Default::default(), parts: None }
    }
}

/// What sessions share besides the published state: the page coordinator and the channel for
/// panel commands.
#[derive(Clone)]
pub struct Shared {
    pub coord: Arc<Mutex<crate::coord::Coord>>,
    pub cmds: mpsc::UnboundedSender<wire::PanelCmd>,
    pub updater: crate::update::Updater,
}

/// Why a session ended.
pub enum SessionEnd {
    /// The link closed or went quiet.
    Closed,
    /// The person asked to update this panel: flash `board`'s firmware on this port.
    Flash { board: String },
}

/// A request from a panel to trigger a game action.
pub struct ActionRequest {
    pub panel: String,
    pub action: String,
    pub hold_ms: u16,
    pub reply: Box<dyn FnOnce(u8) + Send>,
}

/// A byte link to one panel.
pub trait PanelLink: Send {
    /// Reads what's available, waiting at most a few milliseconds. `Ok(0)` means nothing yet.
    fn read_some(&mut self, buf: &mut [u8]) -> io::Result<usize>;
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()>;
    fn name(&self) -> String;
    /// Whether "update this panel" can flash it over this link (USB yes, Wi-Fi no).
    fn can_flash(&self) -> bool {
        true
    }
}

pub struct SerialLink {
    port: Box<dyn serialport::SerialPort>,
    name: String,
}

impl PanelLink for SerialLink {
    fn read_some(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.port.read(buf) {
            Ok(n) => Ok(n),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(0),
            Err(e) => Err(e),
        }
    }
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        // The port's 20 ms timeout is for reading. A big burst (a planet's maps arriving, say)
        // can take longer than that to go out at 921600 baud: that isn't a failure, so keep
        // writing for up to 8 s before giving up on the panel (a panel busy taking in a planet's maps
        // stops reading for a moment; only one that has stopped altogether is dropped). (Before 1.2.8 one slow write
        // closed the port, and the same burst on reconnecting closed it again, for ever.)
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut off = 0;
        while off < bytes.len() {
            match self.port.write(&bytes[off..]) {
                Ok(n) if n > 0 => off += n,
                Ok(_) => {}
                Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock) => {}
                Err(e) => return Err(e),
            }
            if off < bytes.len() && Instant::now() > deadline {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "the panel isn't taking data"));
            }
        }
        match self.port.flush() {
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(()),
            r => r,
        }
    }
    fn name(&self) -> String {
        self.name.clone()
    }
}

/// Records what a panel subscribed to every field would receive, with timestamps, for the
/// desktop simulator: repeated `t_ms:u32 ‖ len:u16 ‖ bytes`.
pub struct RecordLink {
    file: std::io::BufWriter<std::fs::File>,
    start: Instant,
    hello_sent: bool,
    last_ping: Instant,
}

impl RecordLink {
    pub fn create(path: &std::path::Path) -> io::Result<Self> {
        Ok(Self { file: std::io::BufWriter::new(std::fs::File::create(path)?), start: Instant::now(), hello_sent: false, last_ping: Instant::now() })
    }
}

impl PanelLink for RecordLink {
    fn read_some(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.hello_sent {
            // Ping like a real panel so the session doesn't close it as silent.
            if self.last_ping.elapsed() >= PING_EVERY {
                self.last_ping = Instant::now();
                let f = wire::frame(&wire::ping());
                buf[..f.len()].copy_from_slice(&f);
                return Ok(f.len());
            }
            thread::sleep(Duration::from_millis(5));
            return Ok(0);
        }
        // Pretend to be a panel that wants every field.
        self.hello_sent = true;
        let mut p = vec![wire::msg::HELLO, wire::PROTO_VERSION, 1];
        wire::put_str(&mut p, "recorder", 60);
        p.extend_from_slice(&0xFFFFu16.to_le_bytes());
        let f = wire::frame(&p);
        buf[..f.len()].copy_from_slice(&f);
        Ok(f.len())
    }
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        let t = self.start.elapsed().as_millis() as u32;
        self.file.write_all(&t.to_le_bytes())?;
        self.file.write_all(&(bytes.len() as u16).to_le_bytes())?;
        self.file.write_all(bytes)?;
        self.file.flush()
    }
    fn name(&self) -> String {
        "recorder".to_owned()
    }
}

const FULL_RESEND: Duration = Duration::from_secs(2);
const PING_EVERY: Duration = Duration::from_secs(1);
const STATE_EVERY: Duration = Duration::from_millis(33);
const PANEL_SILENT: Duration = Duration::from_secs(10);
/// Bytes of models and pictures sent to a USB panel per 33 ms tick (about 60 KB/s). A panel keeps
/// 4 KB of what arrives and reads it between drawing frames: sent all at once, a ship's model
/// overran that, parts of it were lost, and the panel asked for it again and again (up to 1.2.8
/// that left the hologram without its moving parts: no transformation).
const BULK_PER_TICK: usize = 2048;

/// Runs one panel session until the link fails or the panel goes silent.
pub fn run_session(
    mut link: Box<dyn PanelLink>,
    mut published: watch::Receiver<Published>,
    actions: mpsc::Sender<ActionRequest>,
    shared: Shared,
    version: &str,
    first_bytes: Vec<u8>,
) -> SessionEnd {
    let mut coord_id: Option<u64> = None;
    let leave = |id: Option<u64>| {
        if let Some(id) = id {
            shared.coord.lock().expect("coord").leave(id);
        }
    };
    let port = link.name();
    let end = run_session_inner(&mut link, &mut published, &actions, &shared, version, first_bytes, &mut coord_id);
    leave(coord_id);
    PANELS.lock().expect("panels").remove(&port);
    end
}

/// Ends a session that asked for a firmware update: the port is closed (the link is dropped),
/// then the firmware is written. Returns when the panel has restarted (or the update failed).
pub fn finish(end: SessionEnd, port: &str, shared: &Shared) {
    if let SessionEnd::Flash { board } = end {
        thread::sleep(Duration::from_millis(300));
        if let Err(e) = shared.updater.flash_panel(port, &board) {
            tracing::warn!(port, "panel update: {e:#}");
        }
        thread::sleep(Duration::from_secs(2));
    }
}

#[allow(clippy::too_many_arguments)]
fn run_session_inner(
    link: &mut Box<dyn PanelLink>,
    published: &mut watch::Receiver<Published>,
    actions: &mpsc::Sender<ActionRequest>,
    shared: &Shared,
    version: &str,
    first_bytes: Vec<u8>,
    coord_id: &mut Option<u64>,
) -> SessionEnd {
    let port = link.name();
    let mut board = String::new();
    let mut decoder = wire::Decoder::default();
    let mut text_lines = wire::TextLines::default();
    let mut subs: Option<Vec<usize>> = None; // None until HELLO
    let mut panel_name = String::from("?");
    let mut last_sent: Vec<Option<Value>> = vec![None; FIELDS.len()];
    let mut last_link: Option<LinkState> = None;
    let mut last_full = Instant::now() - FULL_RESEND;
    let mut last_state = Instant::now();
    // Sounds: 0 sends the pack choice once the panel is up; previews from before it connected stay unplayed.
    let mut sound_gen: u32 = 0;
    let mut a11y_gen: u32 = 0;
    let mut night_sent: u8 = 0;
    let mut preview_seq: u32 = crate::sounds::PREVIEW.lock().expect("sounds preview").0;
    let mut last_ping = Instant::now();
    let mut last_rx = Instant::now();
    let mut event_seen = published.borrow().event_seq;
    let mut dead_told = !published.borrow().dead;
    let mut shape_sent: i32 = 0;
    let mut faces_sent: i32 = 0;
    let mut maps_sent: i32 = 0;
    let mut parts_sent: Option<Arc<(i32, Vec<[i16; 7]>)>> = None;
    // Sent again now and then: if the panel lost it (a full serial buffer), the hologram stayed
    // halfway through a transformation until the parts moved again.
    let mut parts_at = Instant::now();
    let mut target_sent: i32 = 0;
    let mut wants_models = true;
    // Planet pictures go out a few chunks per pass, so state messages keep flowing meanwhile.
    let mut planet_sent: [i32; PICS] = [0; PICS];
    let mut missing: Option<Missing> = None;
    let mut unsaid = 0;
    let mut planet_queue: [std::collections::VecDeque<Vec<u8>>; PICS] = Default::default();
    let (plan_tx, plan_rx) = std::sync::mpsc::channel::<(u32, crate::planet::PlanetTex)>();
    let mut plan_seq = 0u32;
    // Models and pictures, framed, waiting to go out at a pace the panel can take (see BULK_PER_TICK).
    let mut bulk: std::collections::VecDeque<Vec<u8>> = std::collections::VecDeque::new();
    let mut last_bulk = Instant::now();
    let mut radio_seq: u64 = 0;
    let mut fine = false;   // it takes the finer pictures
    let mut bulk_budget = if link.can_flash() { BULK_PER_TICK } else { usize::MAX };
    let replies: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let mut buf = [0u8; 1024];
    let mut pending_in = first_bytes;

    loop {
        // Read and handle panel messages.
        let n = if pending_in.is_empty() {
            match link.read_some(&mut buf) {
                Ok(n) => n,
                Err(e) => {
                    tracing::info!(port, panel = panel_name, "panel link closed: {e}");
                    return SessionEnd::Closed;
                }
            }
        } else {
            let n = pending_in.len().min(buf.len());
            buf[..n].copy_from_slice(&pending_in[..n]);
            pending_in.drain(..n);
            n
        };
        for line in text_lines.push(&buf[..n]) {
            tracing::info!(port, "panel says: {line}");
        }
        for payload in decoder.push(&buf[..n]) {
            last_rx = Instant::now();
            match wire::parse_from_panel(&payload) {
                Some(FromPanel::Hello { kind, name, ids, fw, board: b }) => {
                    let indices: Vec<usize> = match ids {
                        None => (0..FIELDS.len()).collect(),
                        Some(ids) => ids.iter().filter_map(|id| index_of(*id)).collect(),
                    };
                    tracing::info!(port, panel = name, kind, fw, board = b, fields = indices.len(), "panel connected");
                    board = b;
                    fine = crate::planet::fine_for(&board, &fw);
                    // The 7" CrowPanel Advance takes its serial through a CH340 with no flow control,
                    // and loses parts of models at the usual pace while it draws: half the pace there.
                    if bulk_budget != usize::MAX && board == "crow70" {
                        bulk_budget = BULK_PER_TICK / 2;
                    }
                    PANELS.lock().expect("panels").insert(
                        port.clone(),
                        PanelInfo { port: port.clone(), name: name.clone(), kind, fw: fw.clone(), board: board.clone(), place: 0, theme: 255 },
                    );
                    wants_models = kind == 1;
                    // A panel switched to a side panel or button box (its role in Settings) stops
                    // taking part in which pages the main panels show.
                    if kind != 1 {
                        if let Some(id) = coord_id.take() {
                            shared.coord.lock().expect("coord").leave(id);
                        }
                    }
                    if kind == 1 && name != "recorder" && coord_id.is_none() {
                        *coord_id = Some(shared.coord.lock().expect("coord").join(&port));
                    }
                    if let Some(id) = *coord_id {
                        shared.coord.lock().expect("coord").set_board(id, &board);
                    }
                    panel_name = name;
                    subs = Some(indices);
                    shape_sent = 0;
                    faces_sent = 0;
                    maps_sent = 0;
                    parts_sent = None;
                    target_sent = 0;
                    planet_sent = [0; PICS];
                    planet_queue.iter_mut().for_each(|q| q.clear());
                    bulk.clear();
                    last_sent.iter_mut().for_each(|v| *v = None);
                    last_link = None;
                    last_full = Instant::now() - FULL_RESEND;
                    if link.write_all(&wire::frame(&wire::welcome(version))).is_err() {
                        return SessionEnd::Closed;
                    }
                }
                Some(FromPanel::Action { req, hold_ms, action }) => {
                    tracing::info!(port, panel = panel_name, action, hold_ms, "action from panel");
                    let replies = Arc::clone(&replies);
                    let request = ActionRequest {
                        panel: panel_name.clone(),
                        action,
                        hold_ms,
                        reply: Box::new(move |status| {
                            replies.lock().expect("replies").push(wire::action_result(req, status));
                        }),
                    };
                    if actions.blocking_send(request).is_err() {
                        return SessionEnd::Closed;
                    }
                }
                Some(FromPanel::Ping) => {}
                Some(FromPanel::Cmd(wire::PanelCmd::ResendModels(_))) if !bulk.is_empty() || planet_queue.iter().any(|q| !q.is_empty()) => {
                    // Still on its way (models go out at the panel's pace): starting again would never finish.
                    tracing::debug!(port, panel = panel_name, "panel asked for models still being sent");
                }
                Some(FromPanel::Cmd(wire::PanelCmd::ResendModels(which))) => {
                    // Only what it said it hasn't got: everything is megabytes, and the panel draws
                    // slowly while it all comes in again. Where it didn't say, the line that did was
                    // probably lost on the way (a serial chip with no flow control): it asks again
                    // in a moment. Only twice running is it a panel too old to say: everything.
                    let said = Missing::bits(which).or(missing.take());
                    unsaid = if said.is_some() { 0 } else { unsaid + 1 };
                    if unsaid == 1 {
                        tracing::debug!(port, panel = panel_name, "panel didn't say which models it missed");
                        continue;
                    }
                    unsaid = 0;
                    let m = said.unwrap_or_else(Missing::all);
                    tracing::info!(port, panel = panel_name, "panel missed part of a model: sending {} again", m.words());
                    if m.ship {
                        shape_sent = 0;
                        faces_sent = 0;
                        maps_sent = 0;
                        parts_sent = None;
                    }
                    if m.target {
                        target_sent = 0;
                    }
                    for k in (0..PICS).filter(|&k| m.pics[k]) {
                        planet_sent[k] = 0;
                        planet_queue[k].clear();
                    }
                }
                // Its globe flown down to somewhere: that ground, for this panel alone.
                Some(FromPanel::Cmd(wire::PanelCmd::View { lat, lon, span_km })) => {
                    if let Some(t) = crate::planet::view(f64::from(lat), f64::from(lon), f64::from(span_km), fine) {
                        planet_queue[10] = crate::planet::payloads(&t).into();
                    }
                }
                // A location map, for this panel alone: on its own thread, as the first look at one
                // is drawn from the game's files.
                Some(FromPanel::Cmd(wire::PanelCmd::Plan(ask))) => {
                    use crate::fields_gen::id;
                    let snap = Arc::clone(&published.borrow().snap);
                    let here: Vec<String> = [id::NAV_STATION, id::LOC_PLACE, id::LOC_BODY]
                        .iter()
                        .filter_map(|f| match snap.get(*f) { Value::Str(s) => Some(s.clone()), _ => None })
                        .collect();
                    plan_seq += 1;
                    let (seq, tx) = (plan_seq, plan_tx.clone());
                    std::thread::spawn(move || crate::roommap::for_panel(&crate::paths::data_dir(), ask, &here, fine, |t| {
                        let _ = tx.send((seq, t));
                    }));
                }
                Some(FromPanel::Cmd(wire::PanelCmd::Rock { mass, res })) => {
                    let ship = match published.borrow().snap.get(crate::fields_gen::id::VEH_NAME) { Value::Str(s) => s.clone(), _ => String::new() };
                    crate::mining::rock_typed(f64::from(mass), f64::from(res), &ship);
                }
                Some(FromPanel::Cmd(wire::PanelCmd::List { list, op, arg })) => {
                    let at = crate::makes::Now::from(&published.borrow().snap);
                    let t = crate::sheets::for_panel(&crate::paths::data_dir(), list, op, arg, &at);
                    planet_queue[14] = crate::planet::payloads(&t).into();
                }
                Some(FromPanel::Cmd(wire::PanelCmd::Sound { snd, pack })) => crate::sounds::on_pc(snd, pack),
                Some(FromPanel::Cmd(wire::PanelCmd::Theme(t))) => {
                    if let Some(pi) = PANELS.lock().expect("panels").get_mut(&port) {
                        pi.theme = t;
                    }
                    // The app picked another theme for it: send that.
                    if let Some(w) = crate::themes::wanted_now(&panel_name).filter(|w| *w != t) {
                        THEME_SET.lock().expect("themes").insert(port.clone(), w);
                    }
                }
                Some(FromPanel::Cmd(wire::PanelCmd::Place(place))) => {
                    if let Some(pi) = PANELS.lock().expect("panels").get_mut(&port) {
                        pi.place = place;
                    }
                    if let Some(id) = *coord_id {
                        shared.coord.lock().expect("coord").place(id, place);
                    }
                }
                Some(FromPanel::Cmd(wire::PanelCmd::PageShown(page))) => {
                    if let Some(id) = *coord_id {
                        shared.coord.lock().expect("coord").shown(id, &page);
                    }
                }
                Some(FromPanel::Cmd(wire::PanelCmd::Update(3))) if !link.can_flash() => {
                    tracing::info!(port, panel = panel_name, "a Wi-Fi panel asked for a firmware update; it updates from its own app");
                }
                Some(FromPanel::Cmd(wire::PanelCmd::Update(3))) => {
                    tracing::info!(port, panel = panel_name, board, "panel asked for a firmware update");
                    return SessionEnd::Flash { board };
                }
                Some(FromPanel::Cmd(c)) => {
                    tracing::info!(port, panel = panel_name, "panel command {c:?}");
                    let _ = shared.cmds.send(c);
                }
                Some(FromPanel::Log(text)) => {
                    if let Some(m) = Missing::said(&text) {
                        missing = Some(m);
                    }
                    tracing::info!(port, panel = panel_name, "panel log: {text}");
                }
                None => {}
            }
        }

        if held(&port) {
            tracing::info!(port, "closing the panel's connection for flashing");
            return SessionEnd::Closed;
        }
        let Some(indices) = subs.as_ref() else {
            continue;
        };
        if last_rx.elapsed() > PANEL_SILENT {
            tracing::warn!(port, panel = panel_name, "panel went silent; closing");
            return SessionEnd::Closed;
        }

        let mut out: Vec<u8> = Vec::new();
        for reply in replies.lock().expect("replies").drain(..) {
            out.extend(wire::frame(&reply));
        }
        if let Some(place) = PLACE_SET.lock().expect("places").remove(&port) {
            out.extend(wire::frame(&wire::setting(1, place)));
        }
        if let Some(t) = THEME_SET.lock().expect("themes").remove(&port) {
            out.extend(wire::frame(&wire::setting(2, t)));
        }
        // Night dimming: how much of its own brightness to use.
        let share = crate::night::SHARE.load(std::sync::atomic::Ordering::Relaxed);
        if share != night_sent {
            night_sent = share;
            out.extend(wire::frame(&wire::setting(8, share)));
        }
        // Cockpit sounds: the pack and alarm choice when it changes (and on connecting), previews
        // asked for since.
        let g = crate::sounds::GEN.load(std::sync::atomic::Ordering::SeqCst);
        if g != sound_gen {
            sound_gen = g;
            let c = crate::sounds::CONFIG.lock().expect("sounds").clone();
            out.extend(wire::frame(&wire::setting(3, crate::sounds::pack_value(&c))));
            out.extend(wire::frame(&wire::setting(5, u8::from(c.pack_alarm))));
        }
        // Accessibility: the bits and the scanning step, on connecting and when they change.
        let g = crate::a11y::GEN.load(std::sync::atomic::Ordering::SeqCst);
        if g != a11y_gen {
            a11y_gen = g;
            let c = crate::a11y::CONFIG.lock().expect("a11y").clone();
            out.extend(wire::frame(&wire::setting(7, c.scan_tenths.clamp(5, 50))));
            out.extend(wire::frame(&wire::setting(6, c.bits())));
        }
        let (pseq, pval) = *crate::sounds::PREVIEW.lock().expect("sounds preview");
        if pseq != preview_seq {
            preview_seq = pseq;
            out.extend(wire::frame(&wire::setting(4, pval)));
        }

        // State: changes at most every 33 ms (30 a second), everything every 2 s.
        if last_state.elapsed() >= STATE_EVERY {
            last_state = Instant::now();
            let pubd = published.borrow_and_update().clone();
            let full = last_full.elapsed() >= FULL_RESEND;
            if full {
                last_full = Instant::now();
            }
            let mine = Value::Str(crate::update::boards_for(&board));
            let mut entries: Vec<(u16, &Value)> = Vec::new();
            for &i in indices {
                let v = if FIELDS[i].0 == crate::fields_gen::id::UPD_BOARDS { &mine } else { &pubd.snap.values[i] };
                let changed = last_sent[i].as_ref().is_none_or(|old| !old.same(v));
                if full || changed {
                    entries.push((FIELDS[i].0, v));
                }
            }
            if !entries.is_empty() || last_link != Some(pubd.link) {
                for payload in wire::state_payloads(pubd.link, &entries) {
                    out.extend(wire::frame(&payload));
                }
                for (id, v) in &entries {
                    if let Some(i) = index_of(*id) {
                        last_sent[i] = Some((*v).clone());
                    }
                }
                last_link = Some(pubd.link);
            }
            // The ship's outline and solid faces: once per session, and again whenever they change.
            if let Some(m) = &pubd.model {
                if m.outline.rev != shape_sent {
                    for payload in crate::shipmodel::shape_payloads(&m.outline) {
                        bulk.push_back(wire::frame(&payload));
                    }
                    shape_sent = m.outline.rev;
                }
                if wants_models && m.faces.rev != faces_sent {
                    for payload in crate::shipmodel::faces_payloads(&m.faces) {
                        bulk.push_back(wire::frame(&payload));
                    }
                    faces_sent = m.faces.rev;
                }
                // Ships that change shape: which part each segment and face moves with.
                if let Some(r) = &m.rig {
                    if r.rev != maps_sent {
                        let one = |v: &[u8]| -> Vec<[i8; 1]> { v.iter().map(|&p| [p as i8]).collect() };
                        let sv = one(&r.seg_part);
                        let segs: Vec<&[i8]> = sv.iter().map(|x| &x[..]).collect();
                        for payload in crate::shipmodel::model_payloads(3, r.rev, &segs, 200) {
                            bulk.push_back(wire::frame(&payload));
                        }
                        if wants_models {
                            let fv = one(&r.face_part);
                            let faces: Vec<&[i8]> = fv.iter().map(|x| &x[..]).collect();
                            for payload in crate::shipmodel::model_payloads(4, r.rev, &faces, 200) {
                                bulk.push_back(wire::frame(&payload));
                            }
                        }
                        maps_sent = r.rev;
                        parts_sent = None;
                    }
                }
            }
            // The radio, to a panel with a speaker, as it comes.
            if crate::radio::has_speaker(&board) {
                let (next, frames) = crate::radio::panel_frames(radio_seq);
                for (k, f) in frames.iter().enumerate() {
                    let mut p = Vec::with_capacity(f.len() + 2);
                    p.push(wire::msg::AUDIO);
                    p.push((next as usize - frames.len() + k) as u8);
                    p.extend_from_slice(f);
                    out.extend(wire::frame(&p));
                }
                radio_seq = next;
            }
            // Where the moving parts are: only once the model they belong to has gone out.
            if let (Some(p), true) = (&pubd.parts, bulk.is_empty()) {
                if parts_sent.as_ref().is_none_or(|s| !Arc::ptr_eq(s, p)) || parts_at.elapsed() >= Duration::from_secs(2) {
                    parts_at = Instant::now();
                    out.extend(wire::frame(&wire::parts_payload(p.0, &p.1)));
                    parts_sent = Some(Arc::clone(p));
                }
            }
            // Location maps asked for: only the newest ask's.
            for (seq, t) in plan_rx.try_iter() {
                if seq == plan_seq {
                    planet_queue[usize::from(t.kind)] = crate::planet::payloads(&t).into();
                }
            }
            if wants_models {
                for k in 0..PICS {
                    if let Some(t) = &pubd.planet[k] {
                        if t.rev != planet_sent[k] {
                            planet_queue[k] = crate::planet::payloads(t.pick(fine)).into();
                            planet_sent[k] = t.rev;
                        }
                    }
                }
                // The picture with least left to send goes first: a cover of a few parts isn't
                // kept waiting behind a big one (on a link that drops frames, a big picture can
                // take minutes, and the cover never came).
                let mut order: Vec<usize> = (0..PICS).filter(|&k| !planet_queue[k].is_empty()).collect();
                order.sort_by_key(|&k| planet_queue[k].len());
                for k in order {
                    if bulk.len() >= if fine { 36 } else { 4 } {
                        break;
                    }
                    for _ in 0..if fine { 48 } else { 12 } {
                        let Some(p) = planet_queue[k].pop_front() else { break };
                        bulk.push_back(wire::frame(&p));
                    }
                }
            }
            if let Some(t) = &pubd.target {
                if wants_models && t.rev != target_sent {
                    for payload in crate::shipmodel::target_payloads(t) {
                        bulk.push_back(wire::frame(&payload));
                    }
                    target_sent = t.rev;
                }
            }
            if let Some(id) = *coord_id {
                let pending = shared.coord.lock().expect("coord").take_pending_auto(id);
                match pending {
                    Some((page, Some(why))) => out.extend(wire::frame(&wire::page_auto(&page, &why))),
                    Some((page, None)) => out.extend(wire::frame(&wire::page(&page))),
                    None => {}
                }
            }
            if !dead_told {
                out.extend(wire::frame(&wire::event(2)));
                dead_told = true;
            }
            for &(seq, code) in &pubd.events {
                if seq > event_seen {
                    out.extend(wire::frame(&wire::event(code)));
                    event_seen = seq;
                }
            }
        }
        if last_ping.elapsed() >= PING_EVERY {
            last_ping = Instant::now();
            out.extend(wire::frame(&wire::ping()));
        }
        // Models and pictures, a tick's worth at a time (always at least one frame).
        if last_bulk.elapsed() >= STATE_EVERY && !bulk.is_empty() {
            last_bulk = Instant::now();
            let mut n = 0;
            while let Some(f) = bulk.front() {
                if n > 0 && n + f.len() > bulk_budget {
                    break;
                }
                n += f.len();
                out.extend(bulk.pop_front().expect("front"));
            }
        }
        if !out.is_empty() && link.write_all(&out).is_err() {
            tracing::info!(port, panel = panel_name, bytes = out.len(), "panel write failed; closing");
            return SessionEnd::Closed;
        }
    }
}

/// What a panel hasn't got of the models and pictures, from the line it logs just before it asks for
/// them again: "missing: outline 3/4 model1 0/2 pic5 1/2; frames ok ..." (held/wanted).
struct Missing {
    ship: bool,
    target: bool,
    pics: [bool; PICS],
}

impl Missing {
    fn all() -> Self {
        Self { ship: true, target: true, pics: [true; PICS] }
    }

    /// As the request itself says it (wire::PanelCmd::ResendModels).
    fn bits(b: u32) -> Option<Self> {
        let on = |k: usize| b >> k & 1 == 1;
        (b != 0).then(|| Self { ship: on(17), target: on(18), pics: std::array::from_fn(|k| k < 17 && on(k)) })
    }

    fn said(line: &str) -> Option<Self> {
        let list = line.trim().strip_prefix("missing:")?.split(';').next()?;
        let mut m = Self { ship: false, target: false, pics: [false; PICS] };
        let mut any = false;
        for w in list.split_whitespace() {
            if w == "outline" {
                m.ship = true;
            } else if w == "model1" {
                m.target = true;
            } else if let Some(k) = w.strip_prefix("pic").and_then(|n| n.parse::<usize>().ok()).filter(|k| *k < PICS) {
                m.pics[k] = true;
            } else {
                continue;
            }
            any = true;
        }
        any.then_some(m)
    }

    fn words(&self) -> String {
        let mut v: Vec<String> = Vec::new();
        if self.ship {
            v.push("the ship".into());
        }
        if self.target {
            v.push("the target".into());
        }
        let p: Vec<String> = (0..PICS).filter(|&k| self.pics[k]).map(|k| k.to_string()).collect();
        if !p.is_empty() {
            v.push(format!("pictures {}", p.join(", ")));
        }
        v.join(", ")
    }
}

/// USB vendor ids of the serial chips on the supported boards: Espressif native USB, WCH CH340/CH343,
/// Silicon Labs CP210x.
const PANEL_VIDS: &[u16] = &[0x303A, 0x1A86, 0x10C4];

pub struct DiscoveryConfig {
    pub explicit_ports: Vec<String>,
    pub scan_all: bool,
    pub baud: u32,
}

fn candidates(cfg: &DiscoveryConfig) -> Vec<String> {
    if !cfg.explicit_ports.is_empty() {
        return cfg.explicit_ports.clone();
    }
    let Ok(ports) = serialport::available_ports() else {
        return Vec::new();
    };
    ports
        .into_iter()
        .filter(|p| {
            cfg.scan_all
                || matches!(&p.port_type, serialport::SerialPortType::UsbPort(u) if PANEL_VIDS.contains(&u.vid))
        })
        .map(|p| p.port_name)
        .collect()
}

/// Opens a port and waits up to `wait` for a HELLO. Returns the open link and the bytes read.
fn probe(name: &str, baud: u32, wait: Duration) -> Option<(SerialLink, Vec<u8>)> {
    let mut port = match serialport::new(name, baud).timeout(Duration::from_millis(20)).open() {
        Ok(p) => p,
        Err(e) => {
            // Say once per port why a likely panel can't be opened (on Linux: permissions).
            static TOLD: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
            let mut told = TOLD.lock().expect("told");
            if !told.iter().any(|t| t == name) && !matches!(e.kind(), serialport::ErrorKind::NoDevice) {
                told.push(name.to_owned());
                tracing::warn!("{}", crate::flasher::open_error(name, &e));
            }
            return None;
        }
    };
    // Leave the ESP32 running: release RTS (reset) before DTR (boot strap).
    let _ = port.write_request_to_send(false);
    let _ = port.write_data_terminal_ready(false);
    let mut link = SerialLink { port, name: name.to_owned() };
    let mut decoder = wire::Decoder::default();
    let mut seen = Vec::new();
    let start = Instant::now();
    let mut buf = [0u8; 512];
    while start.elapsed() < wait {
        let n = link.read_some(&mut buf).ok()?;
        if n == 0 {
            continue;
        }
        seen.extend_from_slice(&buf[..n]);
        if decoder
            .push(&buf[..n])
            .iter()
            .any(|p| matches!(wire::parse_from_panel(p), Some(FromPanel::Hello { .. })))
        {
            return Some((link, seen));
        }
        if seen.len() > 64 * 1024 {
            break;
        }
    }
    None
}

/// Finds panels and starts a session thread for each. Never returns.
pub fn discover_forever(
    cfg: DiscoveryConfig,
    published: watch::Receiver<Published>,
    actions: mpsc::Sender<ActionRequest>,
    shared: Shared,
    version: &'static str,
) {
    let active: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
    let mut not_panels: HashMap<String, Instant> = HashMap::new();
    let mut announced = false;
    loop {
        let ports = candidates(&cfg);
        if !announced {
            tracing::info!("looking for panels on: {}", if ports.is_empty() { "(no candidate ports yet)".to_owned() } else { ports.join(", ") });
            announced = true;
        }
        for name in ports {
            if active.lock().expect("active").contains(&name) || held(&name) {
                continue;
            }
            // A port that didn't answer is probed again only every 30 s, so a radio or other
            // device on it is left alone.
            if not_panels.get(&name).is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
                continue;
            }
            match probe(&name, cfg.baud, Duration::from_millis(2500)) {
                Some((link, first)) => {
                    not_panels.remove(&name);
                    active.lock().expect("active").insert(name.clone());
                    let (published, actions, active, shared) = (published.clone(), actions.clone(), Arc::clone(&active), shared.clone());
                    thread::spawn(move || {
                        let end = run_session(Box::new(link), published, actions, shared.clone(), version, first);
                        finish(end, &name, &shared);
                        active.lock().expect("active").remove(&name);
                    });
                }
                None => {
                    tracing::debug!(port = name, "no panel answered");
                    not_panels.insert(name, Instant::now());
                }
            }
        }
        thread::sleep(Duration::from_secs(2));
    }
}

pub fn list_ports() {
    match serialport::available_ports() {
        Ok(ports) if !ports.is_empty() => {
            for p in ports {
                match p.port_type {
                    serialport::SerialPortType::UsbPort(u) => {
                        let likely = if PANEL_VIDS.contains(&u.vid) { "  <- scanned for panels" } else { "" };
                        println!(
                            "{:<10} USB {:04X}:{:04X}  {}{}",
                            p.port_name,
                            u.vid,
                            u.pid,
                            u.product.unwrap_or_default(),
                            likely
                        );
                    }
                    other => println!("{:<10} {:?}", p.port_name, other),
                }
            }
        }
        Ok(_) => println!("No serial ports found."),
        Err(e) => println!("Couldn't list serial ports: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_a_panel_says_it_misses() {
        let m = Missing::said("missing: pic5 12/13 pic16 0/4; frames ok 81234, bad crc 3, too long 0").expect("some");
        assert!(!m.ship && !m.target);
        assert_eq!((0..PICS).filter(|&k| m.pics[k]).collect::<Vec<_>>(), [5, 16]);
        assert_eq!(m.words(), "pictures 5, 16");
        let m = Missing::said("missing: outline 3/4 model1 0/2; frames ok 1, bad crc 0, too long 0").expect("some");
        assert!(m.ship && m.target && !m.pics.contains(&true));
        // Nothing named, or another line: everything is sent, as before.
        let m = Missing::bits(1 << 17 | 1 << 6 | 1 << 16).expect("some");
        assert_eq!(m.words(), "the ship, pictures 6, 16");
        assert!(Missing::bits(0).is_none());
        assert!(Missing::said("missing:; frames ok 1, bad crc 0, too long 0").is_none());
        assert!(Missing::said("heap low after msg 03/1").is_none());
        assert!(Missing::said("missing: pic99 1/2").is_none());
    }
}
