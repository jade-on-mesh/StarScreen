//! The server: passes sealed messages on inside each group, and keeps the ones meant to last.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::Message;

use crate::{hex, unhex, Id, Wire, MAX_SEALED};

#[derive(Clone, Debug)]
pub struct Limits {
    pub groups: usize,
    pub connections: usize,
    pub per_group: usize,
    pub kept_per_group: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { groups: 200, connections: 500, per_group: 64, kept_per_group: 200 }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Kept {
    /// Unix seconds.
    until: u64,
    /// The sealed message, base64.
    m: String,
}

#[derive(Default)]
struct Room {
    here: Vec<(u64, SyncSender<Vec<u8>>)>,
    kept: HashMap<String, Kept>,
}

#[derive(Default)]
struct State {
    rooms: HashMap<String, Room>,
    connections: usize,
    next: u64,
    dirty: bool,
}

pub struct Server {
    state: Mutex<State>,
    file: Option<PathBuf>,
    limits: Limits,
    stop: AtomicBool,
}

/// A server inside another program (StarScreen itself), until it's stopped or dropped.
pub struct Host {
    pub server: Arc<Server>,
    port: u16,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Host {
    pub fn start(file: PathBuf, listen: (&str, u16)) -> std::io::Result<Host> {
        let l = TcpListener::bind(listen)?;
        let port = l.local_addr()?.port();
        let server = Server::new(Some(file), Limits::default());
        let s = Arc::clone(&server);
        let thread = std::thread::Builder::new().name("friends server".into()).spawn(move || s.run(l))?;
        Ok(Host { server, port, thread: Some(thread) })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.server.stop.store(true, Ordering::SeqCst);
        // (It waits for somebody to come: that's us.)
        let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], self.port).into(), Duration::from_secs(1));
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.server.tidy();
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Server {
    /// `file`: where what's kept is saved, so a restart loses nothing.
    pub fn new(file: Option<PathBuf>, limits: Limits) -> Arc<Server> {
        let mut state = State::default();
        if let Some(saved) = file.as_ref().and_then(|f| std::fs::read(f).ok()) {
            match serde_json::from_slice::<HashMap<String, HashMap<String, Kept>>>(&saved) {
                Ok(m) => state.rooms = m.into_iter().map(|(k, kept)| (k, Room { kept, ..Default::default() })).collect(),
                Err(e) => eprintln!("the saved places couldn't be read ({e}); starting without them"),
            }
        }
        Arc::new(Server { state: Mutex::new(state), file, limits, stop: AtomicBool::new(false) })
    }

    /// (groups, connections, messages kept)
    pub fn count(&self) -> (usize, usize, usize) {
        let s = self.state.lock().expect("state");
        (s.rooms.len(), s.connections, s.rooms.values().map(|r| r.kept.len()).sum())
    }

    /// Lets go of what's out of date, and saves if anything changed.
    pub fn tidy(&self) {
        let saved = {
            let mut s = self.state.lock().expect("state");
            let t = now();
            let mut gone = 0;
            for r in s.rooms.values_mut() {
                let n = r.kept.len();
                r.kept.retain(|_, k| k.until > t);
                gone += n - r.kept.len();
            }
            s.rooms.retain(|_, r| !r.kept.is_empty() || !r.here.is_empty());
            if !std::mem::take(&mut s.dirty) && gone == 0 {
                return;
            }
            serde_json::to_vec(&s.rooms.iter().filter(|(_, r)| !r.kept.is_empty()).map(|(k, r)| (k, &r.kept)).collect::<HashMap<_, _>>())
        };
        if let (Some(f), Ok(b)) = (&self.file, saved) {
            let tmp = f.with_extension("new");
            if let Err(e) = std::fs::write(&tmp, b).and_then(|()| std::fs::rename(&tmp, f)) {
                eprintln!("couldn't save to {}: {e}", f.display());
                self.state.lock().expect("state").dirty = true;
            }
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Serves until the process ends, or a `Host` stops it.
    pub fn run(self: &Arc<Server>, l: TcpListener) {
        let me = Arc::clone(self);
        std::thread::spawn(move || {
            while !me.stopped() {
                std::thread::sleep(Duration::from_secs(5));
                me.tidy();
            }
        });
        for c in l.incoming() {
            if self.stopped() {
                return;
            }
            let Ok(c) = c else {
                // (Out of sockets, say: not round and round at full speed.)
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            let id = {
                let mut s = self.state.lock().expect("state");
                if s.connections >= self.limits.connections {
                    continue;
                }
                s.connections += 1;
                s.next += 1;
                s.next
            };
            let me = Arc::clone(self);
            let done = std::thread::Builder::new().stack_size(256 * 1024).spawn(move || {
                let _ = me.serve(c, id);
                me.leave(id);
            });
            if done.is_err() {
                self.state.lock().expect("state").connections -= 1;
            }
        }
    }

    fn leave(&self, id: u64) {
        let mut s = self.state.lock().expect("state");
        s.connections -= 1;
        for r in s.rooms.values_mut() {
            r.here.retain(|h| h.0 != id);
        }
        s.rooms.retain(|_, r| !r.kept.is_empty() || !r.here.is_empty());
    }

    fn serve(&self, mut c: TcpStream, id: u64) -> Result<(), Box<dyn std::error::Error>> {
        c.set_read_timeout(Some(Duration::from_secs(10)))?;
        c.set_write_timeout(Some(Duration::from_secs(10)))?;
        c.set_nodelay(true)?;
        // A browser (or a tunnel seeing whether we're up) gets a line of text.
        let mut head = [0u8; 2048];
        let n = c.peek(&mut head)?;
        let asked = String::from_utf8_lossy(&head[..n]).to_ascii_lowercase();
        if asked.starts_with("get ") && asked.contains("\r\n\r\n") && !asked.contains("upgrade: websocket") {
            let _ = c.read(&mut head)?;
            let t = "StarScreen friends server: it works.\n";
            write!(c, "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{t}", t.len())?;
            return Ok(());
        }
        #[allow(deprecated)]
        let cfg = WebSocketConfig { max_message_size: Some(MAX_SEALED + 64), max_frame_size: Some(MAX_SEALED + 64), max_write_buffer_size: 1 << 20, ..Default::default() };
        let mut ws = tungstenite::accept_with_config(c, Some(cfg)).map_err(|e| e.to_string())?;
        let room = match ws.read()? {
            Message::Binary(b) if b.len() == 32 => hex(&b),
            _ => return Ok(()),
        };
        let (tx, rx): (_, Receiver<Vec<u8>>) = sync_channel(256);
        let waiting = {
            let mut s = self.state.lock().expect("state");
            if !s.rooms.contains_key(&room) && s.rooms.len() >= self.limits.groups {
                return Ok(());
            }
            let r = s.rooms.entry(room.clone()).or_default();
            if r.here.len() >= self.limits.per_group {
                return Ok(());
            }
            r.here.push((id, tx));
            let t = now();
            r.kept.iter().filter(|(_, k)| k.until > t).filter_map(|(i, k)| Some(Wire::Keep(unhex(i)?, (k.until - t) as u32, B64.decode(&k.m).ok()?).bytes())).collect::<Vec<_>>()
        };
        for w in waiting {
            ws.send(Message::Binary(w))?;
        }
        ws.get_ref().set_read_timeout(Some(Duration::from_millis(100)))?;
        let mut heard = Instant::now();
        // Twenty messages a second, with some to spare for coming back online.
        let (mut budget, mut filled) = (100.0f32, Instant::now());
        while !self.stopped() {
            while let Ok(m) = rx.try_recv() {
                ws.send(Message::Binary(m))?;
            }
            match ws.read() {
                Ok(Message::Binary(b)) => {
                    heard = Instant::now();
                    budget = (budget + filled.elapsed().as_secs_f32() * 20.0).min(100.0);
                    filled = Instant::now();
                    if budget < 1.0 {
                        continue;
                    }
                    budget -= 1.0;
                    if let Some(w) = Wire::read(&b) {
                        self.take(&room, id, w);
                    }
                }
                Ok(Message::Close(_)) => return Ok(()),
                Ok(_) => heard = Instant::now(),
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    if heard.elapsed() > Duration::from_secs(90) {
                        return Ok(());
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        let _ = ws.close(None);
        Ok(())
    }

    fn take(&self, room: &str, from: u64, w: Wire) {
        let mut s = self.state.lock().expect("state");
        let Some(r) = s.rooms.get_mut(room) else { return };
        let changed = match &w {
            Wire::Live(_) => false,
            Wire::Keep(i, secs, m) => {
                let i = hex(i);
                if !r.kept.contains_key(&i) && r.kept.len() >= self.limits.kept_per_group {
                    // Full: the one that would go first makes room.
                    if let Some(k) = r.kept.iter().min_by_key(|(_, k)| k.until).map(|(k, _)| k.clone()) {
                        r.kept.remove(&k);
                    }
                }
                r.kept.insert(i, Kept { until: now() + u64::from(*secs), m: B64.encode(m) });
                true
            }
            Wire::Drop(i) => r.kept.remove(&hex(i)).is_some(),
        };
        let b = w.bytes();
        // (Somebody whose queue is full isn't reading: they miss this one.)
        for (_, tx) in r.here.iter().filter(|h| h.0 != from) {
            let _ = tx.try_send(b.clone());
        }
        s.dirty |= changed;
    }
}

/// Something from the wire as an id, for the tests of others.
pub fn new_id() -> Id {
    crate::random()
}
