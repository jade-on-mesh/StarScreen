//! starscreen-friends: the server a StarScreen group meets on. Runs on a Raspberry Pi, any PC, or a
//! rented server. It can't read what it passes on.

use std::net::TcpListener;
#[cfg(not(windows))]
use std::path::PathBuf;

use friends::server::{Limits, Server};

#[cfg(windows)]
mod windows;

const HELP: &str = "starscreen-friends: the server a StarScreen group meets on

  starscreen-friends [--listen ADDRESS:PORT] [--data FOLDER] [--groups N]

  --listen   where to listen (0.0.0.0:7742: everything on your network can reach it)
  --data     where shared places are kept (this folder)
  --groups   at most this many groups (200)

On Windows, without any of these it asks what to do. Or say it at once (as an administrator):

  --install  set it up on this PC: it starts with Windows, before anybody signs in
  --remove   take it off again

Open http://<this machine>:7742 in a browser to see that it works.";

fn main() {
    let mut listen = format!("0.0.0.0:{}", friends::PORT);
    #[cfg(not(windows))]
    let mut data = PathBuf::from(".");
    #[cfg(windows)]
    let mut data = windows::own_folder();
    #[cfg(windows)]
    let window = {
        use std::io::IsTerminal;
        let args: Vec<String> = std::env::args().skip(1).collect();
        if let Some(flag) = args.iter().find(|a| matches!(a.as_str(), "--install" | "--remove")) {
            let r = windows::as_admin(flag);
            match &r {
                Ok(true) => windows::said(flag),
                Ok(false) => println!("It goes on in the other window."),
                Err(e) => println!("That didn't work: {e}."),
            }
            if args.iter().any(|a| a == "--pause") {
                windows::pause();
            }
            std::process::exit(i32::from(r.is_err()));
        }
        let asked = args.is_empty() && std::io::stdin().is_terminal();
        if asked && matches!(windows::menu(), windows::Choice::Done) {
            return;
        }
        asked
    };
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
            #[cfg(windows)]
            if window {
                println!("{}", if windows::answers() { "The friends server is running on this PC already." } else { "Another program may be using it." });
                windows::pause();
            }
            std::process::exit(1);
        }
    };
    let s = Server::new(Some(data.join("friends-kept.json")), limits);
    println!("StarScreen friends server {} on {listen}, {} places kept", env!("CARGO_PKG_VERSION"), s.count().2);
    #[cfg(windows)]
    if window {
        println!("\nRunning. Keep this window open.");
        windows::where_it_is();
    }
    s.run(l);
}
