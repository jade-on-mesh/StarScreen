//! What goes over the wire to the Galleon 100 SD, as plain bytes: nothing here touches a device.
//!
//! The keyboard is two USB devices. The deck (1b1c:2b18, interface 0) speaks Elgato's public "Gen 2"
//! protocol with three Corsair differences. The keyboard's lights (1b1c:2b0c, interface 1, usage page
//! 0xFF42) speak Corsair's "Bragi". The deck's side is written up by the galdeck project
//! (github.com/cynak/galdeck, docs/protocol.md, CC-BY 4.0), which this follows.
//!
//! Two mistakes freeze the keyboard until it's unplugged: a lighting frame for more LEDs than it has,
//! and a frame whose packets, but for the last, aren't full. `light_packets` can make neither.

pub const VENDOR: u16 = 0x1b1c;
pub const DECK: u16 = 0x2b18;
pub const KEYBOARD: u16 = 0x2b0c;
/// The keyboard's lighting channel. (Interface 0 is the typing, interface 2 says which keys are held:
/// StarScreen opens neither.)
pub const LIGHTS_USAGE_PAGE: u16 = 0xff42;

pub const KEYS: usize = 12;
/// A key's picture, and the screen above the keys.
pub const KEY: u16 = 160;
pub const SCREEN: (u16, u16) = (720, 384);
/// The deck shows what it's sent only while this comes at least twice a second.
pub const KEEP_ALIVE_MS: u64 = 400;

pub type Feature = [u8; 32];

fn feature(b: &[u8]) -> Feature {
    let mut r = [0; 32];
    r[..b.len()].copy_from_slice(b);
    r
}

pub fn keep_alive() -> Feature {
    feature(&[0x03, 0x27])
}

/// Back to the deck's own picture.
pub fn logo() -> Feature {
    feature(&[0x03, 0x02])
}

pub fn brightness(percent: u8) -> Feature {
    feature(&[0x03, 0x08, percent.min(100)])
}

/// Lights around a dial: each fills about a quarter of it. (Seen on a real one: the left dial's are
/// 4 to 7, the right one's 0 to 3, whatever node-elgato-stream-deck says of twelve. Windows' Dynamic
/// Lighting paints over them for as long as it's on.)
pub const RING: usize = 4;

/// One light of a dial's ring: dial 0 left, 1 right; light 0 the top one, then clockwise (the order
/// within a dial is as documented, not seen yet).
pub fn ring(dial: usize, light: usize, c: [u8; 3]) -> Feature {
    const AT: [[usize; RING]; 2] = [[5, 4, 7, 6], [3, 2, 1, 0]];
    ring_raw(AT[dial & 1][light % RING], c)
}

/// By the deck's own number, 0 to 7.
pub fn ring_raw(at: usize, c: [u8; 3]) -> Feature {
    feature(&[0x03, 0x24, (at % (2 * RING)) as u8, c[0], c[1], c[2]])
}

/// Image reports are always this long, zeros after the picture.
const REPORT: usize = 1024;

/// A picture (JPEG, 160 x 160, baseline) for a key: 0 to 11, from the top left.
pub fn key_image(key: usize, jpeg: &[u8]) -> Vec<Vec<u8>> {
    assert!(key < KEYS && !jpeg.is_empty());
    let n = jpeg.chunks(REPORT - 8).count();
    jpeg.chunks(REPORT - 8)
        .enumerate()
        .map(|(i, c)| {
            let mut r = vec![0x02, 0x07, key as u8, u8::from(i + 1 == n)];
            r.extend((c.len() as u16).to_le_bytes());
            r.extend((i as u16).to_le_bytes());
            r.extend(c);
            r.resize(REPORT, 0);
            r
        })
        .collect()
}

/// A picture (JPEG, exactly `w` x `h`, both multiples of 16) for a part of the screen.
pub fn screen_image(x: u16, y: u16, w: u16, h: u16, jpeg: &[u8]) -> Vec<Vec<u8>> {
    assert!(w > 0 && h > 0 && w % 16 == 0 && h % 16 == 0 && x + w <= SCREEN.0 && y + h <= SCREEN.1 && !jpeg.is_empty());
    let n = jpeg.chunks(REPORT - 16).count();
    jpeg.chunks(REPORT - 16)
        .enumerate()
        .map(|(i, c)| {
            let mut r = vec![0x02, 0x0c];
            for v in [x, y, w, h] {
                r.extend(v.to_le_bytes());
            }
            r.push(u8::from(i + 1 == n));
            r.extend((i as u16).to_le_bytes());
            r.extend((c.len() as u16).to_le_bytes());
            r.push(0);
            r.extend(c);
            r.resize(REPORT, 0);
            r
        })
        .collect()
}

/// Something done on the deck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Key(usize, bool),
    /// A dial pressed or let go.
    Dial(usize, bool),
    /// Steps, clockwise positive.
    Turn(usize, i8),
}

/// Keeps what's held down, so each report gives only what changed.
#[derive(Default)]
pub struct Input {
    keys: [bool; KEYS],
    dials: [bool; 2],
}

impl Input {
    pub fn read(&mut self, r: &[u8]) -> Vec<Event> {
        let mut out = Vec::new();
        match r {
            [0x01, 0x00, _, _, k @ ..] if k.len() >= KEYS => {
                for i in 0..KEYS {
                    if (k[i] != 0) != self.keys[i] {
                        self.keys[i] = k[i] != 0;
                        out.push(Event::Key(i, self.keys[i]));
                    }
                }
            }
            [0x01, 0x03, _, _, 0x00, a, b, ..] => {
                for (i, d) in [a, b].into_iter().enumerate() {
                    if (*d != 0) != self.dials[i] {
                        self.dials[i] = *d != 0;
                        out.push(Event::Dial(i, self.dials[i]));
                    }
                }
            }
            [0x01, 0x03, _, _, 0x01, a, b, ..] => {
                out.extend([a, b].into_iter().enumerate().filter(|(_, d)| **d != 0).map(|(i, d)| Event::Turn(i, *d as i8)));
            }
            _ => {}
        }
        out
    }
}

/// The text in the answer to feature report 5 (the deck's firmware).
pub fn firmware(r: &[u8]) -> Option<String> {
    let n = *r.get(1)? as usize;
    let s: String = r.get(6..(n + 2).min(r.len()))?.iter().take_while(|c| **c != 0).map(|c| *c as char).collect();
    (!s.is_empty() && s.chars().all(|c| c.is_ascii_graphic())).then_some(s)
}

// ---- The keyboard's lights ---------------------------------------------------------------------------
//
// As measured on Windows 11 with keyboard firmware 2.3.88 (github.com/Paullux/GalleonCore,
// docs/protocol/README.md, "Live per-key lighting"; the facts, none of its code). Firmware 1.x frames
// its messages another way: StarScreen leaves its lights alone.

/// Lights in a frame: every key by its USB usage number, then the bar along the top at 139 to 145.
pub const LEDS: usize = 146;
pub const BAR: std::ops::Range<usize> = 139..146;
const LIGHT_REPORT: usize = 128;
/// (One more than the report: a leading 0, for "no report number".)
pub type Light = [u8; LIGHT_REPORT + 1];
pub type Frame = [[u8; 3]; LEDS];
/// A frame no more often than this: faster is untried, and stalled typing on other Corsair keyboards.
pub const FRAME_MS: u64 = 50;

pub const SET: u8 = 0x01;
pub const GET: u8 = 0x02;
pub const UNBIND: u8 = 0x05;
pub const WRITE: u8 = 0x06;
pub const WRITE_ON: u8 = 0x07;
pub const OPEN: u8 = 0x0d;
pub const PING: u8 = 0x12;
pub const SESSION: u8 = 0x1b;
/// Property: who lights the keyboard, itself (1) or this PC (2). Nothing else is ever written to it.
pub const MODE: u8 = 0x03;
pub const FIRMWARE: u8 = 0x13;

fn light(session: u8, command: u8, b: &[u8]) -> Light {
    let mut r = [0; LIGHT_REPORT + 1];
    r[2] = 1;
    r[3] = session;
    r[4] = command;
    r[5..5 + b.len()].copy_from_slice(b);
    r
}

pub fn session_start(random: [u8; 4]) -> Light {
    light(0, SESSION, &[1, random[0], random[1], random[2], random[3], 0])
}
pub fn get(session: u8, property: u8) -> Light {
    light(session, GET, &[property, 0])
}
/// Not kept: unplugging the keyboard gives its lights back to it.
pub fn lights_ours(session: u8, ours: bool) -> Light {
    light(session, SET, &[MODE, 0, if ours { 2 } else { 1 }, 0])
}
pub fn lights_open(session: u8) -> Light {
    light(session, OPEN, &[0, 0x22, 0])
}
pub fn lights_unbind(session: u8) -> Light {
    light(session, UNBIND, &[1, 0])
}
pub fn ping(session: u8) -> Light {
    light(session, PING, &[])
}

/// A whole frame, always 440 bytes. Every packet but the last is full.
pub fn light_packets(session: u8, f: &Frame) -> Vec<Light> {
    let mut d = vec![0x12, 0x00];
    d.extend(f.iter().flatten());
    let (first, rest) = d.split_at(LIGHT_REPORT - 9);
    let mut h = vec![0];
    h.extend((d.len() as u32).to_le_bytes());
    h.extend(first);
    let mut v = vec![light(session, WRITE, &h)];
    v.extend(rest.chunks(LIGHT_REPORT - 5).map(|c| light(session, WRITE_ON, &[&[0], c].concat())));
    v
}

/// The only messages that may be sent to the keyboard. It has others that reset it, put it in its
/// bootloader or rewrite its keys: nothing but these gets past here, whatever calls it.
pub fn allowed(r: &[u8]) -> bool {
    let [0, 0, 1, session, command, b @ ..] = r else { return false };
    if r.len() != LIGHT_REPORT + 1 {
        return false;
    }
    let ends = |n: usize| b[n..].iter().all(|x| *x == 0);
    match *command {
        SESSION => *session == 0 && b[0] == 1 && ends(5),
        GET => matches!(b[0], MODE | FIRMWARE) && ends(1),
        SET => b[0] == MODE && b[1] == 0 && matches!(b[2], 1 | 2) && ends(3),
        OPEN => b[..3] == [0, 0x22, 0] && ends(3),
        UNBIND => b[..2] == [1, 0] && ends(2),
        PING => ends(0),
        WRITE => b[..7] == [0, 0xb8, 1, 0, 0, 0x12, 0],
        WRITE_ON => b[0] == 0,
        _ => false,
    }
}

/// What a report from the lighting channel is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Done(Vec<u8>),
    Refused(u8),
    /// The keyboard has forgotten this session.
    Expired,
    /// The answer to somebody else: another program is talking to the keyboard.
    Foreign,
}

pub fn answer(r: &[u8], session: u8, command: u8) -> Answer {
    match r {
        [0, 15, ..] => Answer::Expired,
        [0, 0, s, c, status, d @ ..] if *s == session && *c == command => {
            if *status == 0 { Answer::Done(d.to_vec()) } else { Answer::Refused(*status) }
        }
        _ => Answer::Foreign,
    }
}

/// The light under a key, by the name StarScreen's key binds use ("n", "f5", "lshift").
pub fn led(name: &str) -> Option<usize> {
    let n = name.to_ascii_lowercase();
    let b = n.as_bytes();
    if b.len() == 1 && b[0].is_ascii_lowercase() {
        return Some(4 + usize::from(b[0] - b'a'));
    }
    if b.len() == 1 && b[0].is_ascii_digit() {
        return Some(if b[0] == b'0' { 39 } else { 29 + usize::from(b[0] - b'0') });
    }
    if let Some(f) = n.strip_prefix('f').and_then(|f| f.parse::<usize>().ok()).filter(|f| (1..=12).contains(f)) {
        return Some(57 + f);
    }
    Some(match n.as_str() {
        "enter" => 40, "escape" => 41, "backspace" => 42, "tab" => 43, "space" => 44,
        "minus" => 45, "equals" => 46, "lbracket" => 47, "rbracket" => 48, "backslash" => 49,
        "semicolon" => 51, "apostrophe" => 52, "grave" => 53, "comma" => 54, "period" => 55, "slash" => 56, "capslock" => 57,
        "print" => 70, "scrolllock" => 71, "pause" => 72, "insert" => 73, "home" => 74, "pgup" => 75, "delete" => 76, "end" => 77, "pgdn" => 78,
        "right" => 79, "left" => 80, "down" => 81, "up" => 82,
        "lctrl" => 105, "lshift" => 106, "lalt" => 107, "lwin" => 108, "rctrl" => 109, "rshift" => 110, "ralt" => 111, "fn" => 122,
        _ => return None,
    })
}

/// How far along the keyboard a light is, 0 at the left to 1 at the right, for a sweep.
pub fn across(led_at: usize) -> Option<f32> {
    if BAR.contains(&led_at) {
        return Some((led_at - BAR.start) as f32 / 6.0);
    }
    const ROWS: [(&str, f32); 6] = [
        ("escape f1 f2 f3 f4 f5 f6 f7 f8 f9 f10 f11 f12 print scrolllock pause", 0.0),
        ("grave 1 2 3 4 5 6 7 8 9 0 minus equals backspace insert home pgup", 0.0),
        ("tab q w e r t y u i o p lbracket rbracket backslash delete end pgdn", 0.0),
        ("capslock a s d f g h j k l semicolon apostrophe enter", 0.0),
        ("lshift z x c v b n m comma period slash rshift", 0.0),
        ("lctrl lwin lalt space ralt fn rctrl", 0.0),
    ];
    // (Where each key sits, near enough: in key widths from the left edge.)
    const AT: [&[f32]; 6] = [
        &[0.5, 2.1, 3.1, 4.1, 5.1, 6.5, 7.5, 8.5, 9.5, 10.9, 11.9, 12.9, 13.9, 15.4, 16.4, 17.4],
        &[0.5, 1.5, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5, 8.5, 9.5, 10.5, 11.5, 12.5, 14.0, 15.4, 16.4, 17.4],
        &[0.7, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.2, 15.4, 16.4, 17.4],
        &[0.9, 2.2, 3.2, 4.2, 5.2, 6.2, 7.2, 8.2, 9.2, 10.2, 11.2, 12.2, 13.8],
        &[1.1, 2.7, 3.7, 4.7, 5.7, 6.7, 7.7, 8.7, 9.7, 10.7, 11.7, 13.5],
        &[0.6, 1.8, 3.0, 6.8, 10.6, 11.8, 14.2],
    ];
    if let Some(x) = [(80, 15.4), (81, 16.4), (82, 16.4), (79, 17.4)].iter().find(|(l, _)| *l == led_at) {
        return Some(x.1 / 17.9);
    }
    for (r, (names, _)) in ROWS.iter().enumerate() {
        if let Some(i) = names.split(' ').position(|n| led(n) == Some(led_at)) {
            return Some(AT[r][i] / 17.9);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deck_reports() {
        assert_eq!(&keep_alive()[..3], &[3, 0x27, 0]);
        assert_eq!(&ring(0, 0, [1, 2, 3])[..6], &[3, 0x24, 5, 1, 2, 3]);
        assert_eq!(&ring(1, 3, [1, 2, 3])[..6], &[3, 0x24, 0, 1, 2, 3]);
        let j: Vec<u8> = (0..2500u32).map(|i| i as u8).collect();
        let k = key_image(7, &j);
        assert_eq!((k.len(), k.iter().all(|r| r.len() == 1024)), (3, true));
        assert_eq!(&k[0][..8], &[2, 7, 7, 0, 0xf8, 3, 0, 0]);
        assert_eq!(&k[2][..8], &[2, 7, 7, 1, 0xd4, 1, 2, 0]);
        let s = screen_image(16, 32, 160, 64, &j);
        assert_eq!(&s[2][..16], &[2, 12, 16, 0, 32, 0, 160, 0, 64, 0, 1, 2, 0, 0xe4, 1, 0]);
        let back: Vec<u8> = s.iter().flat_map(|r| r[16..16 + usize::from(u16::from_le_bytes([r[13], r[14]]))].to_vec()).collect();
        assert_eq!(back, j);
        // One chunk exactly: still marked as the last.
        assert_eq!(key_image(0, &[1; 1016]).iter().map(|r| r[3]).collect::<Vec<_>>(), [1]);
    }

    #[test]
    #[should_panic]
    fn a_picture_the_deck_would_shear() {
        screen_image(0, 0, 720, 8, &[1]);
    }

    #[test]
    fn keys_and_dials() {
        let mut i = Input::default();
        let mut r = vec![1, 0, 0, 0];
        r.extend([0; 12]);
        r[4 + 5] = 1;
        assert_eq!(i.read(&r), [Event::Key(5, true)]);
        assert_eq!(i.read(&r), []);
        r[4 + 5] = 0;
        assert_eq!(i.read(&r), [Event::Key(5, false)]);
        assert_eq!(i.read(&[1, 3, 0, 0, 1, 0xfe, 3]), [Event::Turn(0, -2), Event::Turn(1, 3)]);
        assert_eq!(i.read(&[1, 3, 0, 0, 0, 0, 1]), [Event::Dial(1, true)]);
        assert_eq!(i.read(&[]), []);
        assert_eq!(i.read(&[1, 9, 9]), []);
    }

    #[test]
    fn a_light_frame_as_it_was_measured() {
        // F1 green, as in the published log: its green byte is the 63rd of the second report.
        let mut f: Frame = [[0; 3]; LEDS];
        f[led("f1").unwrap()] = [0, 255, 0];
        let p = light_packets(1, &f);
        assert_eq!(p.len(), 4);
        assert_eq!(&p[0][..12], &[0, 0, 1, 1, 6, 0, 0xb8, 1, 0, 0, 0x12, 0]);
        assert_eq!(&p[1][..6], &[0, 0, 1, 1, 7, 0]);
        assert_eq!(p[1].iter().position(|b| *b == 255), Some(1 + 63));
        // Full, but for the last, and 440 bytes in all.
        let mut g: Frame = [[9; 3]; LEDS];
        g[145] = [7, 8, 9];
        let p = light_packets(3, &g);
        assert!(p[..3].iter().all(|x| x[128] == 9));
        let d: Vec<u8> = p[0][10..].iter().chain(p[1..].iter().flat_map(|x| x[6..].iter())).copied().collect();
        assert_eq!(&d[437..440], &[7, 8, 9]);
        assert!(d[440..].iter().all(|b| *b == 0));
        assert!(p.iter().all(|x| allowed(x)));
    }

    #[test]
    fn nothing_else_reaches_the_keyboard() {
        for r in [session_start([1, 2, 3, 4]), get(1, MODE), get(0, FIRMWARE), lights_ours(1, true), lights_ours(1, false), lights_open(1), lights_unbind(1), ping(1)] {
            assert!(allowed(&r));
        }
        // Factory reset, its two bootloaders, sleep, another property, another file, a pairing ping.
        for (c, b) in [(0x0f, vec![1]), (SET, vec![3, 0, 3]), (SET, vec![3, 0, 5]), (SET, vec![3, 0, 4]), (SET, vec![0xea, 0, 1]), (OPEN, vec![0, 2, 0]), (OPEN, vec![0, 0x22, 1]), (PING, vec![1]), (0x0b, vec![1, 0]), (0x0c, vec![1, 0]), (WRITE, vec![0, 0xb9, 1, 0, 0, 0x12, 0]), (GET, vec![0x55])] {
            assert!(!allowed(&light(1, c, &b)), "{c:#x} {b:?}");
        }
        assert!(!allowed(&[0; 129]) && !allowed(&[]) && !allowed(&ping(1)[..100]));
    }

    #[test]
    fn answers_and_names() {
        assert_eq!(answer(&[0, 0, 1, 2, 0, 1, 0], 1, GET), Answer::Done(vec![1, 0]));
        assert_eq!(answer(&[0, 0, 1, 1, 3], 1, SET), Answer::Refused(3));
        assert_eq!(answer(&[0, 0, 0, 2, 0], 1, GET), Answer::Foreign);
        assert_eq!(answer(&[0, 15, 1, 2, 0], 1, GET), Answer::Expired);
        assert_eq!((led("n"), led("0"), led("1"), led("F1"), led("f12"), led("lshift"), led("wheel")), (Some(17), Some(39), Some(30), Some(58), Some(69), Some(106), None));
        assert!(across(led("a").unwrap()).unwrap() < across(led("l").unwrap()).unwrap());
        assert_eq!((across(139), across(145), across(200)), (Some(0.0), Some(1.0), None));
        let mut r = [0u8; 32];
        r[1] = 12;
        r[6..14].copy_from_slice(b"3.06.006");
        assert_eq!(firmware(&r).as_deref(), Some("3.06.006"));
    }
}
