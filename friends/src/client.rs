//! One group's connection to its server, kept up in the background.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use tungstenite::Message;

use crate::{host_port, Group, Id, Keys, Wire};

#[derive(Clone, Debug)]
pub enum Out {
    Live(Value),
    /// Kept for this many seconds under this id; the same id again replaces it.
    Keep(Id, u32, Value),
    Drop(Id),
}

#[derive(Clone, Debug, PartialEq)]
pub enum In {
    /// Connected (again): say what should be there.
    Online,
    Live(Value),
    /// Its id, the seconds it has left, what it says.
    Kept(Id, u32, Value),
    Dropped(Id),
}

pub const CONNECTING: u8 = 1;
pub const ONLINE: u8 = 2;
pub const OFFLINE: u8 = 3;

pub struct Link {
    out: Sender<Out>,
    pub inbox: Receiver<In>,
    state: Arc<AtomicU8>,
    trouble: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
}

impl Link {
    pub fn start(g: &Group) -> Option<Link> {
        let keys = g.keys()?;
        let (out, rx) = channel();
        let (tx, inbox) = channel();
        let (state, stop, trouble) = (Arc::new(AtomicU8::new(CONNECTING)), Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(String::new())));
        let (server, st, sp, tr) = (g.server.clone(), Arc::clone(&state), Arc::clone(&stop), Arc::clone(&trouble));
        std::thread::Builder::new()
            .name("friends".into())
            .spawn(move || {
                let mut wait = 2;
                while !sp.load(Ordering::Relaxed) {
                    st.store(CONNECTING, Ordering::Relaxed);
                    let began = Instant::now();
                    let r = session(&server, &keys, &rx, &tx, &st, &sp);
                    st.store(OFFLINE, Ordering::Relaxed);
                    if let Err(e) = r {
                        *tr.lock().expect("trouble") = e;
                    }
                    // Tries again after 2 s, then longer each time, up to a minute.
                    wait = if began.elapsed() > Duration::from_secs(60) { 2 } else { (wait * 2).min(60) };
                    let until = Instant::now() + Duration::from_secs(wait);
                    while Instant::now() < until && !sp.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    // What was meant for then isn't news now. (Places are sent again on coming online.)
                    while rx.try_recv().is_ok() {}
                }
            })
            .ok()?;
        Some(Link { out, inbox, state, trouble, stop })
    }

    pub fn send(&self, o: Out) {
        let _ = self.out.send(o);
    }
    pub fn state(&self) -> u8 {
        self.state.load(Ordering::Relaxed)
    }
    /// Why it isn't connected, in words.
    pub fn trouble(&self) -> String {
        if self.state() == ONLINE { String::new() } else { self.trouble.lock().expect("trouble").clone() }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// (Its timeouts are set on the connection itself: on Windows, one set on a `try_clone` stays there.)
enum Stream {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Stream {
    fn wait(&self, ms: u64) {
        let s = match self {
            Stream::Plain(s) => s,
            Stream::Tls(s) => &s.sock,
        };
        let _ = s.set_read_timeout(Some(Duration::from_millis(ms)));
    }
}
impl Read for Stream {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.read(b),
            Stream::Tls(s) => s.read(b),
        }
    }
}
impl Write for Stream {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.write(b),
            Stream::Tls(s) => s.write(b),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            Stream::Tls(s) => s.flush(),
        }
    }
}

fn session(server: &str, keys: &Keys, rx: &Receiver<Out>, tx: &Sender<In>, state: &AtomicU8, stop: &AtomicBool) -> Result<(), String> {
    let (scheme, rest) = server.split_once("://").ok_or("the address isn't one")?;
    let (host, port) = host_port(rest).ok_or("the address isn't one")?;
    let port = port.unwrap_or(if scheme == "wss" { 443 } else { crate::PORT });
    let addr = (host, port).to_socket_addrs().ok().and_then(|mut a| a.next()).ok_or_else(|| format!("no server is called {host}"))?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(8)).map_err(|_| format!("nothing answers at {host}"))?;
    let _ = tcp.set_nodelay(true);
    // (Long while shaking hands, then short, to look in on what's to be sent.)
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(10)));
    let stream = if scheme == "wss" {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        #[allow(deprecated)]
        let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = host.to_owned().try_into().map_err(|_| "the address isn't one".to_owned())?;
        Stream::Tls(Box::new(rustls::StreamOwned::new(rustls::ClientConnection::new(Arc::new(cfg), name).map_err(|e| e.to_string())?, tcp)))
    } else {
        Stream::Plain(tcp)
    };
    stream.wait(10_000);
    let (mut ws, _) = tungstenite::client(format!("{server}/"), stream).map_err(|_| format!("{host} answers, but isn't a friends server"))?;
    let lost = |_: tungstenite::Error| "the connection was lost".to_owned();
    ws.send(Message::Binary(keys.room.to_vec())).map_err(lost)?;
    ws.get_ref().wait(100);
    while rx.try_recv().is_ok() {}
    state.store(ONLINE, Ordering::Relaxed);
    let _ = tx.send(In::Online);
    let mut pinged = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        while let Ok(o) = rx.try_recv() {
            let seal = |v: &Value| keys.seal(v.to_string().as_bytes());
            let w = match &o {
                Out::Live(v) => Wire::Live(seal(v)),
                Out::Keep(id, secs, v) => Wire::Keep(*id, *secs, seal(v)),
                Out::Drop(id) => Wire::Drop(*id),
            };
            ws.send(Message::Binary(w.bytes())).map_err(lost)?;
        }
        if pinged.elapsed() > Duration::from_secs(25) {
            pinged = Instant::now();
            ws.send(Message::Ping(Vec::new())).map_err(lost)?;
        }
        match ws.read() {
            Ok(Message::Binary(b)) => {
                let open = |s: &[u8]| keys.open(s).and_then(|p| serde_json::from_slice::<Value>(&p).ok());
                let got = match Wire::read(&b) {
                    Some(Wire::Live(s)) => open(&s).map(In::Live),
                    Some(Wire::Keep(id, secs, s)) => open(&s).map(|v| In::Kept(id, secs, v)),
                    Some(Wire::Drop(id)) => Some(In::Dropped(id)),
                    None => None,
                };
                if let Some(g) = got {
                    if tx.send(g).is_err() {
                        return Ok(());
                    }
                }
            }
            Ok(Message::Close(_)) => return Err("the server closed the connection (it may be full)".into()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return Err(lost(e)),
        }
    }
    let _ = ws.close(None);
    let _ = ws.flush();
    Ok(())
}
