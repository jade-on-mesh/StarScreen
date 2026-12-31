//! StarScreen's friends: groups of players who share places and short messages.
//!
//! What's sent is what the player typed or chose to share. Nothing here reads the game: Star Citizen's
//! Developer Terms keep telemetry on each player's own devices, and don't let it be pooled.
//!
//! A group is a random key. Everything is sealed with it (ChaCha20-Poly1305) before it leaves the PC;
//! the server knows a group only by a number made from the key, and can't read or make up a message.
//! Everybody in a group holds the same key: what's meant for one of them is only shown to that one,
//! but it isn't hidden from the others by the encryption.
//!
//! On the wire (WebSocket, binary): first the group's 32-byte number. Then, both ways:
//!   0 sealed                       passed on to whoever is there
//!   1 id:16 seconds:u32 sealed     kept for that long too, and given to those who come later
//!   2 id:16                        no longer kept
pub mod client;
pub mod server;

use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

pub const LIVE: u8 = 0;
pub const KEEP: u8 = 1;
pub const DROP: u8 = 2;
/// The longest message, sealed.
pub const MAX_SEALED: usize = 2048;
/// The longest anything is kept.
pub const MAX_KEEP_S: u32 = 90 * 24 * 3600;
pub const PORT: u16 = 7742;

pub type Id = [u8; 16];

pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    SystemRandom::new().fill(&mut b).expect("random numbers");
    b
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
pub fn unhex(s: &str) -> Option<Id> {
    if s.len() != 32 || !s.is_ascii() {
        return None;
    }
    let v: Option<Vec<u8>> = (0..16).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()).collect();
    v?.try_into().ok()
}

/// A group as it's saved and invited to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    #[serde(rename = "n")]
    pub name: String,
    /// "wss://pi.example.ts.net" or "ws://192.168.1.20:7742".
    #[serde(rename = "s")]
    pub server: String,
    /// 16 random bytes. Whoever has them is in the group.
    #[serde(rename = "k")]
    pub key: String,
}

const INVITE: &str = "SSF1.";

impl Group {
    pub fn new(name: &str, server: &str) -> Option<Group> {
        Some(Group { name: clean(name, 30), server: server_url(server)?, key: B64.encode(random::<16>()) }).filter(|g| !g.name.is_empty())
    }

    /// The text to send a friend.
    pub fn invite(&self) -> String {
        format!("{INVITE}{}", B64.encode(serde_json::to_vec(self).expect("json")))
    }

    /// An invite as it was pasted: with whatever came round it.
    pub fn from_invite(s: &str) -> Option<Group> {
        let at = s.find(INVITE)? + INVITE.len();
        let code: String = s[at..].chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
        let g: Group = serde_json::from_slice(&B64.decode(code).ok()?).ok()?;
        (B64.decode(&g.key).ok()?.len() == 16).then_some(())?;
        Some(Group { name: clean(&g.name, 30), server: server_url(&g.server)?, key: g.key }).filter(|g| !g.name.is_empty())
    }

    pub fn keys(&self) -> Option<Keys> {
        let k = B64.decode(&self.key).ok().filter(|k| k.len() == 16)?;
        let made = |what: &[u8]| -> [u8; 32] { ring::hmac::sign(&ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &k), what).as_ref().try_into().expect("32 bytes") };
        Some(Keys { aead: LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, &made(b"starscreen friends seal")).expect("key")), room: made(b"starscreen friends room") })
    }
}

/// Text from outside: one line, no controls, no field separators, at most `n` characters.
pub fn clean(s: &str, n: usize) -> String {
    let t: String = s.chars().map(|c| if c.is_control() || c == '|' { ' ' } else { c }).collect();
    t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(n).collect()
}

/// The server's address as it's typed: "pi.local", "192.168.1.20", "https://x.ts.net", "wss://...".
/// A name on the internet gets wss; a number, or a name at home, ws and the usual port.
pub fn server_url(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('/');
    if s.is_empty() || s.chars().any(|c| c.is_whitespace() || c.is_control()) || s.len() > 200 {
        return None;
    }
    let (scheme, rest) = match s.split_once("://") {
        Some(("ws" | "http", r)) => ("ws", r),
        Some(("wss" | "https", r)) => ("wss", r),
        Some(_) => return None,
        None => (if plain(host_port(s)?.0) { "ws" } else { "wss" }, s),
    };
    let (host, port) = host_port(rest)?;
    Some(match port {
        Some(p) => format!("{scheme}://{host}:{p}"),
        None if scheme == "ws" => format!("ws://{host}:{PORT}"),
        None => format!("wss://{host}"),
    })
}

fn plain(host: &str) -> bool {
    // (No certificate is made out to a number, so those are always plain; what's inside is sealed anyway.)
    host.parse::<std::net::Ipv4Addr>().is_ok() || !host.contains('.') || host.ends_with(".local") || host.ends_with(".lan")
}

/// "name:port" in its parts; nothing after them is taken.
pub fn host_port(s: &str) -> Option<(&str, Option<u16>)> {
    let (h, p) = match s.rsplit_once(':') {
        Some((h, p)) => (h, Some(p.parse().ok().filter(|p| *p > 0)?)),
        None => (s, None),
    };
    (!h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))).then_some((h, p))
}

pub struct Keys {
    aead: LessSafeKey,
    /// The group's number to the server.
    pub room: [u8; 32],
}

impl Keys {
    pub fn seal(&self, plain: &[u8]) -> Vec<u8> {
        let nonce = random::<12>();
        let mut b = plain.to_vec();
        self.aead.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(&self.room[..]), &mut b).expect("seal");
        [&nonce[..], &b].concat()
    }

    pub fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        let (nonce, rest) = sealed.split_at_checked(12)?;
        let mut b = rest.to_vec();
        let n = self.aead.open_in_place(Nonce::assume_unique_for_key(nonce.try_into().ok()?), Aad::from(&self.room[..]), &mut b).ok()?.len();
        b.truncate(n);
        Some(b)
    }
}

/// A message on the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wire {
    Live(Vec<u8>),
    Keep(Id, u32, Vec<u8>),
    Drop(Id),
}

impl Wire {
    pub fn bytes(&self) -> Vec<u8> {
        match self {
            Wire::Live(s) => [&[LIVE], &s[..]].concat(),
            Wire::Keep(id, secs, s) => [&[KEEP], &id[..], &secs.to_be_bytes(), s].concat(),
            Wire::Drop(id) => [&[DROP], &id[..]].concat(),
        }
    }

    pub fn read(b: &[u8]) -> Option<Wire> {
        let sized = |s: &[u8]| (28..=MAX_SEALED).contains(&s.len()).then(|| s.to_vec());
        match b.split_first()? {
            (&LIVE, s) => Some(Wire::Live(sized(s)?)),
            (&KEEP, r) if r.len() > 20 => Some(Wire::Keep(r[..16].try_into().ok()?, u32::from_be_bytes(r[16..20].try_into().ok()?).min(MAX_KEEP_S), sized(&r[20..])?)),
            (&DROP, r) => Some(Wire::Drop(r.try_into().ok()?)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invites() {
        let g = Group::new("Red Wing", "https://pi.tail1234.ts.net/").unwrap();
        assert_eq!(g.server, "wss://pi.tail1234.ts.net");
        assert_eq!(Group::from_invite(&format!("Join us! {}\nsee you", g.invite())), Some(g.clone()));
        assert_eq!(Group::from_invite("SSF1.rubbish"), None);
        let cut = &g.invite()[..60];
        assert_eq!(Group::from_invite(cut), None);
        assert_ne!(Group::new("Red Wing", "pi.local").unwrap().key, g.key);
    }

    #[test]
    fn addresses() {
        for (typed, url) in [
            ("192.168.1.20", Some("ws://192.168.1.20:7742")), ("friends-pi", Some("ws://friends-pi:7742")), ("pi.local:9000", Some("ws://pi.local:9000")), ("100.90.1.2", Some("ws://100.90.1.2:7742")), ("203.0.113.5", Some("ws://203.0.113.5:7742")),
            ("friends.example.com", Some("wss://friends.example.com")), ("http://10.0.0.5:7742/", Some("ws://10.0.0.5:7742")), ("wss://a.b:8443", Some("wss://a.b:8443")),
            ("", None), ("ftp://x", None), ("a b", None), ("a.b/path", None), ("user@host", None), ("a:99999", None),
        ] {
            assert_eq!(server_url(typed).as_deref(), url, "{typed}");
        }
    }

    #[test]
    fn sealed_for_the_group_only() {
        let (a, b) = (Group::new("A", "x").unwrap(), Group::new("A", "x").unwrap());
        let (ka, kb) = (a.keys().unwrap(), b.keys().unwrap());
        assert_ne!(ka.room, kb.room);
        let s = ka.seal(b"hello");
        assert_eq!(a.keys().unwrap().open(&s).as_deref(), Some(&b"hello"[..]));
        assert_eq!(kb.open(&s), None);
        let mut bad = s.clone();
        bad[15] ^= 1;
        assert_eq!((ka.open(&bad), ka.open(b"short")), (None, None));
    }

    #[test]
    fn wire() {
        let s = vec![7; 40];
        for w in [Wire::Live(s.clone()), Wire::Keep([3; 16], 3600, s.clone()), Wire::Drop([9; 16])] {
            assert_eq!(Wire::read(&w.bytes()), Some(w));
        }
        for b in [vec![], vec![0; 5], vec![1; 20], vec![2; 3], vec![9; 60], vec![0; MAX_SEALED + 2]] {
            assert_eq!(Wire::read(&b), None);
        }
        assert_eq!(unhex(&hex(&[0xab; 16])), Some([0xab; 16]));
        assert_eq!(unhex("zz"), None);
        assert_eq!(clean("  a|b\nc  d ", 5), "a b c");
    }
}
