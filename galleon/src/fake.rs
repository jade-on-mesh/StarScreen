//! A pretend Galleon for the tests.
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use crate::device::{Pipe, Result};
use crate::proto;

/// The keyboard as it's documented, and stricter: whatever would freeze or shear on the real one
/// fails the test here.
#[derive(Default)]
pub struct Board {
    pub ours: bool,
    // The deck: pictures as they come in, and what shows (always one behind).
    pub coming: HashMap<(u8, u16, u16), Vec<u8>>,
    pub waiting: HashMap<u8, ((u16, u16), Vec<u8>)>,
    pub keys: HashMap<u8, Vec<u8>>,
    pub screen: Vec<u8>,
    pub rings: [[u8; 3]; 24],
    // The lights.
    pub firmware: [u8; 3],
    pub mode: u8,
    pub session: u8,
    pub open: bool,
    pub frame: Vec<u8>,
    pub due: usize,
    pub lit: Vec<u8>,
    pub frames: usize,
    pub out: VecDeque<Vec<u8>>,
    pub silent: bool,
}

#[derive(Clone)]
pub struct Fake(pub Rc<RefCell<Board>>);

impl Fake {
    pub fn new() -> Fake {
        Fake(Rc::new(RefCell::new(Board { firmware: [2, 3, 88], mode: 1, ..Default::default() })))
    }
}

impl Pipe for Fake {
    fn sleep(&mut self, _: u64) {}
    fn feature(&mut self, r: &[u8]) -> Result<()> {
        let mut b = self.0.borrow_mut();
        assert_eq!((r.len(), r[0]), (32, 3));
        match r[1] {
            0x27 => b.ours = true,
            0x02 => b.ours = false,
            0x08 => assert!(r[2] <= 100),
            0x24 => b.rings[r[2] as usize] = [r[3], r[4], r[5]],
            x => panic!("feature {x:#x}"),
        }
        Ok(())
    }
    fn get_feature(&mut self, r: &mut [u8]) -> Result<usize> {
        assert_eq!(r[0], 5);
        r[1] = 12;
        r[6..14].copy_from_slice(b"3.06.006");
        Ok(32)
    }
    fn read(&mut self, r: &mut [u8], _: i32) -> Result<usize> {
        Ok(self.0.borrow_mut().out.pop_front().map_or(0, |x| {
            r[..x.len()].copy_from_slice(&x);
            x.len()
        }))
    }
    fn write(&mut self, r: &[u8]) -> Result<()> {
        let mut b = self.0.borrow_mut();
        let w = |i: usize| u16::from_le_bytes([r[i], r[i + 1]]);
        if r.len() == 1024 {
            assert!(b.ours, "the deck isn't listening");
            let (id, last, len, part, at, size) = match r[1] {
                7 => (r[2], r[3], w(4), w(6), 8, (160, 160)),
                12 => (100, r[10], w(13), w(11), 16, (w(6), w(8))),
                x => panic!("image {x}"),
            };
            let k = if id == 100 { (id, w(2), w(4)) } else { (id, 0, 0) };
            if part == 0 {
                b.coming.remove(&k);
            }
            let mut had = b.coming.remove(&k).unwrap_or_default();
            assert_eq!(had.len(), part as usize * (1024 - at), "a part missing");
            had.extend(&r[at..at + len as usize]);
            if last == 0 {
                b.coming.insert(k, had);
                return Ok(());
            }
            // A real JPEG, of the size it says.
            let mut d = jpeg_decoder::Decoder::new(&had[..]);
            d.decode().expect("a whole picture");
            let i = d.info().unwrap();
            assert_eq!((i.width, i.height), size);
            // It shows when the next one comes.
            if let Some((_, before)) = b.waiting.insert(id, (size, had)) {
                if id == 100 { b.screen = before } else { b.keys.insert(id, before); }
            }
            return Ok(());
        }
        assert_eq!(r.len(), 129);
        assert!(proto::allowed(r));
        if b.silent {
            return Ok(());
        }
        let (s, c, d) = (r[3], r[4], &r[5..]);
        let ok = |b: &mut Board, x: &[u8]| {
            let mut o = vec![0, 0, s, c, 0];
            o.extend(x);
            o.resize(128, 0);
            b.out.push_back(o);
        };
        if c != proto::SESSION && !(c == proto::GET && s == 0) {
            assert_eq!(s, b.session, "the wrong session");
        }
        match c {
            proto::SESSION => {
                b.session = 4;
                ok(&mut b, &[d[1], d[2], d[3], d[4], 4]);
            }
            proto::GET if d[0] == proto::FIRMWARE => {
                let f = b.firmware;
                ok(&mut b, &f);
            }
            proto::GET => {
                let m = b.mode;
                ok(&mut b, &[m, 0]);
            }
            proto::SET => {
                b.mode = d[2];
                ok(&mut b, &[]);
            }
            proto::OPEN => {
                assert_eq!(b.mode, 2);
                b.open = true;
                ok(&mut b, &[]);
            }
            proto::UNBIND => {
                b.open = false;
                ok(&mut b, &[]);
            }
            proto::WRITE => {
                assert!(b.open);
                b.due = u32::from_le_bytes([d[1], d[2], d[3], d[4]]) as usize;
                assert_eq!(b.due, 440, "this length freezes the keyboard");
                b.frame = d[5..].to_vec();
                ok(&mut b, &[]);
            }
            proto::WRITE_ON => {
                assert!(b.open && b.frame.len() < b.due, "more than the frame");
                let n = (b.due - b.frame.len()).min(123);
                b.frame.extend(&d[1..1 + n]);
                if b.frame.len() == b.due {
                    b.lit = b.frame[2..].to_vec();
                    b.frames += 1;
                }
                ok(&mut b, &[]);
            }
            _ => ok(&mut b, &[]),
        }
        Ok(())
    }
}
