//! Leaves one place with the server on this PC (CI: does the installed one keep it?).

use friends::client::{Link, Out, ONLINE};

fn main() {
    let g = friends::Group::new("Test", "ws://127.0.0.1").expect("a group");
    let l = Link::start(&g).expect("a link");
    let t = std::time::Instant::now();
    while l.state() != ONLINE {
        assert!(t.elapsed().as_secs() < 10, "no server: {}", l.trouble());
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    l.send(Out::Keep(friends::random(), 3600, serde_json::json!({"what": "Good mining"})));
    std::thread::sleep(std::time::Duration::from_secs(1));
}
