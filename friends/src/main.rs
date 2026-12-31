//! starscreen-friends: the server a StarScreen group meets on. Runs on a Raspberry Pi, any PC, or a
//! rented server. It can't read what it passes on.

use std::net::TcpListener;
use std::path::PathBuf;

use friends::server::{Limits, Server};

const HELP: &str = "starscreen-friends: the server a StarScreen group meets on

  starscreen-friends [--listen ADDRESS:PORT] [--data FOLDER] [--groups N]

  --listen   where to listen (0.0.0.0:7742: everything on your network can reach it)
  --data     where shared places are kept (this folder)
  --groups   at most this many groups (200)

Open http://<this machine>:7742 in a browser to see that it works.";

fn main() {
    let mut listen = format!("0.0.0.0:{}", friends::PORT);
    let mut data = PathBuf::from(".");
    let mut limits = Limits::default();
    let mut a = std::env::args().skip(1);
    while let Some(k) = a.next() {
        let v = match k.as_str() {
            "--listen" | "--data" | "--groups" => a.next(),
            _ => None,
        };
        match (k.as_str(), v) {
            ("--listen", Some(v)) => listen = v,
            ("--data", Some(v)) => data = v.into(),
            ("--groups", Some(v)) if v.parse::<usize>().is_ok() => limits.groups = v.parse().expect("checked"),
            ("--help" | "-h", _) => return println!("{HELP}"),
            _ => {
                eprintln!("{HELP}");
                std::process::exit(2);
            }
        }
    }
    if let Err(e) = std::fs::create_dir_all(&data) {
        eprintln!("can't use {}: {e}", data.display());
        std::process::exit(1);
    }
    let l = match TcpListener::bind(&listen) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("can't listen on {listen}: {e}");
            std::process::exit(1);
        }
    };
    let s = Server::new(Some(data.join("friends-kept.json")), limits);
    println!("StarScreen friends server {} on {listen}, {} places kept", env!("CARGO_PKG_VERSION"), s.count().2);
    s.run(l);
}
