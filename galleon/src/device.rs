//! The deck and the lights, over anything that carries reports: the real USB devices, or in the tests a
//! pretend keyboard that checks every byte.

use std::time::{Duration, Instant};

use crate::proto::{self, Answer, Event, Frame, Input};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Not plugged in, or another program has it.
    NotFound(String),
    Usb(String),
    /// Firmware StarScreen doesn't know how to light.
    OldFirmware(String),
    NoAnswer,
    Refused(u8),
    /// Another program lights the keyboard: StarScreen keeps out of its way.
    SomebodyElse,
    /// Stopped after two failures in a row, before anything could freeze.
    GaveUp,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotFound(w) => write!(f, "{w}"),
            Error::Usb(e) => write!(f, "USB: {e}"),
            Error::OldFirmware(v) => write!(f, "the keyboard's firmware is {v}; lighting it needs 2.x (update it in Corsair Web Hub)"),
            Error::NoAnswer => write!(f, "the keyboard didn't answer"),
            Error::Refused(s) => write!(f, "the keyboard refused (status {s})"),
            Error::SomebodyElse => write!(f, "another program is lighting the keyboard"),
            Error::GaveUp => write!(f, "stopped after two failures in a row"),
        }
    }
}
impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub trait Pipe {
    fn write(&mut self, r: &[u8]) -> Result<()>;
    fn feature(&mut self, r: &[u8]) -> Result<()>;
    fn get_feature(&mut self, r: &mut [u8]) -> Result<usize>;
    /// Bytes read; 0 when nothing came in time.
    fn read(&mut self, r: &mut [u8], ms: i32) -> Result<usize>;
    /// (The pretend keyboard doesn't wait.)
    fn sleep(&mut self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

// ---- The deck ------------------------------------------------------------------------------------------

pub struct Deck<P: Pipe> {
    pipe: P,
    alive: Instant,
    input: Input,
    pub firmware: String,
}

impl<P: Pipe> Deck<P> {
    /// Takes the deck over: it shows what StarScreen sends for as long as this is polled.
    pub fn new(mut pipe: P) -> Result<Deck<P>> {
        pipe.sleep(200);
        let mut b = [0u8; 32];
        b[0] = 5;
        let firmware = pipe.get_feature(&mut b).ok().and_then(|n| proto::firmware(&b[..n.min(32)])).unwrap_or_else(|| "unknown".into());
        pipe.feature(&proto::keep_alive())?;
        // Coming over it sets its own lights and picture: what's sent before that's done is lost.
        pipe.sleep(1000);
        pipe.feature(&proto::keep_alive())?;
        Ok(Deck { pipe, alive: Instant::now(), input: Input::default(), firmware })
    }

    fn keep_alive(&mut self) -> Result<()> {
        let since = self.alive.elapsed();
        if since >= Duration::from_millis(proto::KEEP_ALIVE_MS) {
            self.feature(&proto::keep_alive())?;
            if since >= Duration::from_secs(2) {
                // It had gone back to its own picture: taken over again, as at the start.
                self.pipe.sleep(1000);
                self.feature(&proto::keep_alive())?;
            }
            self.alive = Instant::now();
        }
        Ok(())
    }

    /// (Sent close together these get mixed up: a moment after each.)
    fn feature(&mut self, r: &[u8]) -> Result<()> {
        self.pipe.feature(r)?;
        self.pipe.sleep(2);
        Ok(())
    }

    fn send(&mut self, reports: &[Vec<u8>], moving: bool) -> Result<()> {
        // The deck shows a picture when the next one comes. One that stays is sent twice; in a moving
        // picture the next frame does it.
        for _ in 0..if moving { 1 } else { 2 } {
            for r in reports {
                self.keep_alive()?;
                self.pipe.write(r)?;
            }
        }
        Ok(())
    }

    pub fn key(&mut self, key: usize, jpeg: &[u8], moving: bool) -> Result<()> {
        self.send(&proto::key_image(key, jpeg), moving)
    }

    pub fn screen(&mut self, jpeg: &[u8], moving: bool) -> Result<()> {
        self.part(0, 0, proto::SCREEN.0, proto::SCREEN.1, jpeg, moving)
    }

    pub fn part(&mut self, x: u16, y: u16, w: u16, h: u16, jpeg: &[u8], moving: bool) -> Result<()> {
        self.send(&proto::screen_image(x, y, w, h, jpeg), moving)
    }

    /// One light by the deck's own number, to find out which it is.
    pub fn ring_raw(&mut self, at: usize, c: [u8; 3]) -> Result<()> {
        self.keep_alive()?;
        self.feature(&proto::ring_raw(at, c))
    }

    /// A dial's lights, from the top, clockwise.
    pub fn ring(&mut self, dial: usize, colors: [[u8; 3]; proto::RING]) -> Result<()> {
        self.keep_alive()?;
        for (i, c) in colors.into_iter().enumerate() {
            self.feature(&proto::ring(dial, i, c))?;
        }
        Ok(())
    }

    pub fn brightness(&mut self, percent: u8) -> Result<()> {
        self.keep_alive()?;
        self.feature(&proto::brightness(percent))
    }

    /// What was pressed or turned, waiting up to `ms` for it. Call this often: it keeps the deck ours.
    pub fn poll(&mut self, ms: u64) -> Result<Vec<Event>> {
        let end = Instant::now() + Duration::from_millis(ms);
        let mut b = [0u8; 512];
        loop {
            self.keep_alive()?;
            let left = end.saturating_duration_since(Instant::now()).as_millis().min(100) as i32;
            let n = self.pipe.read(&mut b, left)?;
            let e = self.input.read(&b[..n]);
            if !e.is_empty() || Instant::now() >= end {
                return Ok(e);
            }
        }
    }

    /// Back to the deck's own picture. (It goes back by itself too, once the messages stop.)
    pub fn release(&mut self) {
        let _ = self.feature(&proto::logo());
    }
}

// ---- The lights ----------------------------------------------------------------------------------------

/// The keyboard's lights, ours until this is dropped: the keyboard never takes them back by itself.
pub struct Lights<P: Pipe> {
    pipe: P,
    session: u8,
    pub firmware: String,
    held: bool,
    failed: u8,
    checked: Instant,
    shown: Option<Instant>,
}

const ANSWER_MS: u64 = 500;

impl<P: Pipe> Lights<P> {
    pub fn new(mut pipe: P, random: [u8; 4]) -> Result<Lights<P>> {
        // Listen first: if another program (Corsair Web Hub) is talking to it, leave it be.
        let mut b = [0u8; 128];
        for _ in 0..30 {
            if pipe.read(&mut b, 100)? > 0 {
                return Err(Error::SomebodyElse);
            }
        }
        let mut l = Lights::meet(pipe, random)?;
        l.held = true;
        l.ask(&proto::lights_ours(l.session, true))?;
        l.ask(&proto::lights_open(l.session))?;
        l.pipe.sleep(500);
        Ok(l)
    }

    /// For a program that died with the lights: they're given back, and nothing else is touched.
    pub fn give_back(pipe: P, random: [u8; 4]) -> Result<()> {
        Lights::meet(pipe, random).map(|_| ())
    }

    fn meet(pipe: P, random: [u8; 4]) -> Result<Lights<P>> {
        let mut l = Lights { pipe, session: 0, firmware: String::new(), held: false, failed: 0, checked: Instant::now(), shown: None };
        let f = l.ask(&proto::get(0, proto::FIRMWARE))?;
        l.firmware = format!("{}.{}.{}", f.first().unwrap_or(&0), f.get(1).unwrap_or(&0), f.get(2).unwrap_or(&0));
        if *f.first().unwrap_or(&0) < 2 {
            return Err(Error::OldFirmware(l.firmware.clone()));
        }
        let s = l.ask(&proto::session_start(random))?;
        // (Its answer: the four random bytes, then the session's number.)
        l.session = *s.get(4).filter(|n| **n > 0).ok_or(Error::NoAnswer)?;
        // Left lit by a program that died: given back first.
        if l.mode()? != 1 {
            l.held = true;
            l.release()?;
        }
        Ok(l)
    }

    fn mode(&mut self) -> Result<u8> {
        Ok(self.ask(&proto::get(self.session, proto::MODE))?.first().copied().unwrap_or(0))
    }

    /// Sends one message and waits for its answer.
    fn ask(&mut self, r: &proto::Light) -> Result<Vec<u8>> {
        assert!(proto::allowed(r), "a message StarScreen may not send to the keyboard");
        // (The answer to the start of a session comes under session 0.)
        let (session, command) = (r[3], r[4]);
        self.pipe.write(r)?;
        let end = Instant::now() + Duration::from_millis(ANSWER_MS);
        let mut b = [0u8; 128];
        loop {
            let left = end.saturating_duration_since(Instant::now()).as_millis() as i32;
            let n = self.pipe.read(&mut b, left)?;
            if n == 0 {
                return Err(Error::NoAnswer);
            }
            match proto::answer(&b[..n], session, command) {
                Answer::Done(d) => return Ok(d),
                Answer::Refused(s) => return Err(Error::Refused(s)),
                Answer::Expired => return Err(Error::NoAnswer),
                Answer::Foreign => return Err(Error::SomebodyElse),
            }
        }
    }

    /// Lights every key and the bar at once. False: too soon after the last one, so it was left out.
    pub fn show(&mut self, f: &Frame) -> Result<bool> {
        if !self.held {
            return Err(Error::GaveUp);
        }
        if self.shown.is_some_and(|t| t.elapsed() < Duration::from_millis(proto::FRAME_MS)) {
            return Ok(false);
        }
        self.shown = Some(Instant::now());
        let r = self.frame(f);
        match r {
            Ok(()) => self.failed = 0,
            // Not given back: that would cut into the other program's work.
            Err(Error::SomebodyElse) => {
                self.held = false;
                return Err(Error::SomebodyElse);
            }
            Err(e) => {
                self.failed += 1;
                if self.failed >= 2 {
                    let _ = self.release();
                    return Err(Error::GaveUp);
                }
                return Err(e);
            }
        }
        Ok(true)
    }

    fn frame(&mut self, f: &Frame) -> Result<()> {
        // Every second: still ours? (Another program takes them without a word.)
        if self.checked.elapsed() >= Duration::from_secs(1) {
            self.checked = Instant::now();
            if self.mode()? != 2 {
                return Err(Error::SomebodyElse);
            }
        }
        for p in proto::light_packets(self.session, f) {
            self.ask(&p)?;
        }
        Ok(())
    }

    /// Gives the lights back to the keyboard's own effects. Every step is tried, whatever the one before did.
    pub fn release(&mut self) -> Result<()> {
        if !self.held {
            return Ok(());
        }
        self.held = false;
        let _ = self.ask(&proto::lights_unbind(self.session));
        let _ = self.ask(&proto::lights_ours(self.session, false));
        match self.mode() {
            Ok(1) => Ok(()),
            Ok(_) => Err(Error::Refused(0)),
            Err(e) => Err(e),
        }
    }
}

impl<P: Pipe> Drop for Lights<P> {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Fake;

    #[test]
    fn pictures_that_stay_show_at_once() {
        let f = Fake::new();
        let mut d = Deck::new(f.clone()).unwrap();
        assert_eq!(d.firmware, "3.06.006");
        let (a, b) = (include_bytes!("../assets/flying/k0.jpg"), include_bytes!("../assets/flying/k1.jpg"));
        d.key(3, a, false).unwrap();
        assert_eq!(f.0.borrow().keys[&3], a);
        d.key(3, b, false).unwrap();
        assert_eq!(f.0.borrow().keys[&3], b);
        let s = include_bytes!("../assets/flying/screen.jpg");
        d.screen(s, true).unwrap();
        assert!(f.0.borrow().screen.is_empty(), "one behind, as on the real one");
        d.screen(s, true).unwrap();
        assert_eq!(f.0.borrow().screen, s);
        d.ring(0, std::array::from_fn(|i| [i as u8 + 1; 3])).unwrap();
        assert_eq!((f.0.borrow().rings[12], f.0.borrow().rings[23]), ([1; 3], [12; 3]));
        d.release();
        assert!(!f.0.borrow().ours);
    }

    #[test]
    fn lights_and_back() {
        let f = Fake::new();
        {
            let mut l = Lights::new(f.clone(), [9, 8, 7, 6]).unwrap();
            assert_eq!((l.firmware.as_str(), f.0.borrow().mode), ("2.3.88", 2));
            let mut x: Frame = [[1, 2, 3]; proto::LEDS];
            x[17] = [0, 255, 0];
            assert_eq!(l.show(&x), Ok(true));
            assert_eq!(l.show(&x), Ok(false), "20 a second at most");
            assert_eq!(&f.0.borrow().lit[17 * 3..18 * 3], &[0, 255, 0]);
            assert_eq!(f.0.borrow().lit.len(), 438);
        }
        let b = f.0.borrow();
        assert_eq!((b.mode, b.open, b.frames), (1, false, 1), "given back when it's dropped");
    }

    #[test]
    fn keeps_out_of_the_way() {
        // Talking already.
        let f = Fake::new();
        f.0.borrow_mut().out.push_back(vec![0; 128]);
        assert_eq!(Lights::new(f.clone(), [0; 4]).err(), Some(Error::SomebodyElse));
        // Old firmware: read, and nothing more.
        let f = Fake::new();
        f.0.borrow_mut().firmware = [1, 3, 70];
        assert_eq!(Lights::new(f.clone(), [0; 4]).err(), Some(Error::OldFirmware("1.3.70".into())));
        assert_eq!(f.0.borrow().mode, 1);
        // Another program takes the lights: nothing more is sent, not even the giving back.
        let f = Fake::new();
        let mut l = Lights::new(f.clone(), [0; 4]).unwrap();
        f.0.borrow_mut().mode = 1;
        l.checked = Instant::now() - Duration::from_secs(2);
        assert_eq!(l.show(&[[0; 3]; proto::LEDS]), Err(Error::SomebodyElse));
        drop(l);
        assert!(f.0.borrow().open);
        // A keyboard left lit by a crash is given back before it's taken.
        let f = Fake::new();
        f.0.borrow_mut().mode = 2;
        drop(Lights::new(f.clone(), [0; 4]).unwrap());
        assert_eq!(f.0.borrow().mode, 1);
    }

    #[test]
    fn given_back_for_a_program_that_died() {
        let f = Fake::new();
        std::mem::forget(Lights::new(f.clone(), [0; 4]).unwrap());
        assert_eq!(f.0.borrow().mode, 2);
        Lights::give_back(f.clone(), [1; 4]).unwrap();
        assert_eq!((f.0.borrow().mode, f.0.borrow().open), (1, false));
        // Nothing to give back: only asked.
        Lights::give_back(f.clone(), [1; 4]).unwrap();
        assert_eq!(f.0.borrow().mode, 1);
    }

    #[test]
    fn gives_up_before_it_freezes() {
        let f = Fake::new();
        let mut l = Lights::new(f.clone(), [0; 4]).unwrap();
        f.0.borrow_mut().silent = true;
        assert_eq!(l.show(&[[0; 3]; proto::LEDS]), Err(Error::NoAnswer));
        std::thread::sleep(Duration::from_millis(55));
        assert_eq!(l.show(&[[0; 3]; proto::LEDS]), Err(Error::GaveUp));
        assert_eq!(l.show(&[[0; 3]; proto::LEDS]), Err(Error::GaveUp));
    }

    #[test]
    fn what_was_pressed() {
        let f = Fake::new();
        let mut d = Deck::new(f.clone()).unwrap();
        f.0.borrow_mut().out.push_back(vec![1, 3, 3, 0, 1, 0xff, 0]);
        assert_eq!(d.poll(20).unwrap(), [Event::Turn(0, -1)]);
        assert_eq!(d.poll(5).unwrap(), []);
    }
}
