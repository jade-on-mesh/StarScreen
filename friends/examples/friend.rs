//! A stand-in friend, to try StarScreen's side: joins an invite, shares a place, says what it hears.
use friends::client::{In, Link, Out};
use serde_json::json;
fn main() {
    let mut a = std::env::args().skip(1);
    let g = friends::Group::from_invite(&a.next().expect("an invite")).expect("a whole invite");
    let name = a.next().unwrap_or_else(|| "Vexa".into());
    let l = Link::start(&g).expect("link");
    let at = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let mut last = 0;
    for i in l.inbox.iter_timeout() {
        if let Some(i) = i {
            println!("{i:?}");
            if i == In::Online {
                l.send(Out::Keep(friends::random(), 10800, json!({"t": "place", "place": {"from": name, "what": "Good Quantainium", "name": "Shubin SAL-2", "body": "Lyria", "system": "Stanton", "until": at() + 10800}})));
                l.send(Out::Keep(friends::random(), 10800, json!({"t": "place", "place": {"from": name, "what": "Tonight's plan", "name": "2 stops", "stops": [["Shubin SAL-2", "Lyria", 0], ["Humboldt Mines", "Lyria", 0]], "until": at() + 10800}})));
                l.send(Out::Live(json!({"t": "say", "at": at(), "from": name, "text": "On my way"})));
            }
        }
        if at() - last > 15 {
            last = at();
            l.send(Out::Live(json!({"t": "here", "at": last, "from": name})));
        }
    }
}
trait Ticks<T> {
    fn iter_timeout(&self) -> impl Iterator<Item = Option<T>>;
}
impl<T> Ticks<T> for std::sync::mpsc::Receiver<T> {
    fn iter_timeout(&self) -> impl Iterator<Item = Option<T>> {
        std::iter::from_fn(|| Some(self.recv_timeout(std::time::Duration::from_millis(500)).ok()))
    }
}
