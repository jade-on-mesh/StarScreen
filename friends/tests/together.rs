//! Friends on a real server, over real sockets.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use friends::client::{In, Link, Out, ONLINE};
use friends::server::{Host, Limits, Server};
use friends::{random, Group};
use serde_json::json;

fn serve(file: Option<std::path::PathBuf>, limits: Limits) -> (Arc<Server>, String) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap().to_string();
    let s = Server::new(file, limits);
    let run = s.clone();
    std::thread::spawn(move || run.run(l));
    (s, at)
}

fn next(l: &Link) -> Option<In> {
    l.inbox.recv_timeout(Duration::from_secs(3)).ok()
}
fn join(g: &Group) -> Link {
    let l = Link::start(g).unwrap();
    assert_eq!(next(&l), Some(In::Online), "{}", l.trouble());
    assert_eq!(l.state(), ONLINE);
    l
}

#[test]
fn places_wait_for_whoever_comes_later() {
    let dir = std::env::temp_dir().join(format!("friends-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("kept.json");
    let (s, at) = serve(Some(file.clone()), Limits::default());
    let g = Group::new("Red Wing", &format!("ws://{at}")).unwrap();
    let a = join(&g);
    let id = random();
    a.send(Out::Keep(id, 3600, json!({"what": "Good mining"})));
    a.send(Out::Live(json!({"say": "too early"})));
    // Until it's there.
    let t = Instant::now();
    while s.count().2 == 0 && t.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let b = join(&g);
    match next(&b) {
        Some(In::Kept(i, left, v)) => assert_eq!((i, v["what"].as_str(), (3590..=3600).contains(&left)), (id, Some("Good mining"), true)),
        x => panic!("{x:?}"),
    }
    // Live both ways, and nothing comes back to who sent it.
    b.send(Out::Live(json!({"say": "On my way"})));
    assert_eq!(next(&a), Some(In::Live(json!({"say": "On my way"}))));
    // Another group on the same server hears none of it, and the server can't read it.
    let c = join(&Group::new("Others", &format!("ws://{at}")).unwrap());
    a.send(Out::Live(json!({"say": "secret plan"})));
    assert_eq!(next(&b), Some(In::Live(json!({"say": "secret plan"}))));
    assert!(c.inbox.recv_timeout(Duration::from_millis(300)).is_err());
    s.tidy();
    let kept = std::fs::read_to_string(&file).unwrap();
    assert!(!kept.contains("mining") && kept.contains("until"));
    // A restart keeps it; taken away, it's gone for all.
    let (s2, at2) = serve(Some(file), Limits::default());
    assert_eq!(s2.count().2, 1);
    let moved = Group { server: format!("ws://{at2}"), ..g.clone() };
    let d = join(&moved);
    assert!(matches!(next(&d), Some(In::Kept(i, _, _)) if i == id));
    let e = join(&moved);
    assert!(matches!(next(&e), Some(In::Kept(..))));
    d.send(Out::Drop(id));
    assert_eq!(next(&e), Some(In::Dropped(id)));
    assert_eq!(s2.count().2, 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn what_is_kept_runs_out() {
    let (s, at) = serve(None, Limits { kept_per_group: 2, ..Default::default() });
    let g = Group::new("A", &format!("ws://{at}")).unwrap();
    let (a, b) = (join(&g), join(&g));
    for (n, secs) in [(1u8, 1), (2, 500), (3, 900)] {
        a.send(Out::Keep([n; 16], secs, json!(n)));
        assert!(matches!(next(&b), Some(In::Kept(..))));
    }
    assert_eq!(s.count().2, 2, "the one that would have gone first made room");
    a.send(Out::Keep([4; 16], 1, json!(4)));
    next(&b);
    std::thread::sleep(Duration::from_millis(2100));
    s.tidy();
    assert_eq!(s.count().2, 1);
}

#[test]
fn a_browser_and_rubbish() {
    let (s, at) = serve(None, Limits { groups: 1, ..Default::default() });
    let mut c = TcpStream::connect(&at).unwrap();
    c.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    let mut t = String::new();
    c.read_to_string(&mut t).unwrap();
    assert!(t.starts_with("HTTP/1.1 200") && t.contains("it works"));
    let mut c = TcpStream::connect(&at).unwrap();
    c.write_all(&[0xff; 500]).unwrap();
    let a = join(&Group::new("A", &format!("ws://{at}")).unwrap());
    // Full: a second group isn't let in, and is told so.
    let b = Link::start(&Group::new("B", &format!("ws://{at}")).unwrap()).unwrap();
    let t = Instant::now();
    while b.trouble().is_empty() && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!b.trouble().is_empty());
    assert_eq!(s.count().0, 1);
    drop(a);
    let t = Instant::now();
    while s.count().0 > 0 && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(s.count().0, 0, "nobody there and nothing kept: forgotten");
}

#[test]
fn nobody_home() {
    let l = Link::start(&Group::new("A", "ws://127.0.0.1:9").unwrap()).unwrap();
    let t = Instant::now();
    while l.trouble().is_empty() && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(l.trouble(), "nothing answers at 127.0.0.1");
}

#[test]
fn a_server_inside_the_app_starts_and_stops() {
    let dir = std::env::temp_dir().join(format!("friends-host-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("kept.json");
    let h = Host::start(file.clone(), ("127.0.0.1", 0)).unwrap();
    let port = h.port();
    let g = Group::new("Red Wing", &format!("ws://127.0.0.1:{port}")).unwrap();
    let a = join(&g);
    a.send(Out::Keep(random(), 3600, json!({"what": "Loot"})));
    let t = Instant::now();
    while h.server.count().2 == 0 && t.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let t = Instant::now();
    drop(h);
    assert!(t.elapsed() < Duration::from_secs(3));
    let t = Instant::now();
    while a.state() == ONLINE && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_ne!(a.state(), ONLINE);
    // On again at the same address, with what was kept, and the friend finds it by itself.
    let h = Host::start(file, ("127.0.0.1", port)).unwrap();
    assert_eq!(h.server.count().2, 1);
    let t = Instant::now();
    while a.state() != ONLINE && t.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(a.state(), ONLINE);
}
