//! A walk through everything StarScreen wants from a real Galleon, with questions for whoever is at it,
//! and a report at the end.

use std::fmt::Write;
use std::time::{Duration, Instant};

use crate::device::{Deck, Error, Lights, Pipe};
use crate::proto::{self, Event, Frame};

/// The person at the keyboard.
pub trait Person {
    fn say(&mut self, line: &str);
    /// A line they've typed since, if any.
    fn heard(&mut self) -> Option<String>;
    /// The window is being closed: give everything back.
    fn leaving(&mut self) -> bool;
}

pub struct Scene {
    pub screen: &'static [u8],
    pub keys: [&'static [u8]; 12],
}

macro_rules! scene {
    ($screen:literal, $key:literal) => {
        Scene {
            screen: include_bytes!(concat!("../assets/", $screen, ".jpg")),
            keys: [
                include_bytes!(concat!("../assets/", $key, "0.jpg")), include_bytes!(concat!("../assets/", $key, "1.jpg")),
                include_bytes!(concat!("../assets/", $key, "2.jpg")), include_bytes!(concat!("../assets/", $key, "3.jpg")),
                include_bytes!(concat!("../assets/", $key, "4.jpg")), include_bytes!(concat!("../assets/", $key, "5.jpg")),
                include_bytes!(concat!("../assets/", $key, "6.jpg")), include_bytes!(concat!("../assets/", $key, "7.jpg")),
                include_bytes!(concat!("../assets/", $key, "8.jpg")), include_bytes!(concat!("../assets/", $key, "9.jpg")),
                include_bytes!(concat!("../assets/", $key, "10.jpg")), include_bytes!(concat!("../assets/", $key, "11.jpg")),
            ],
        }
    };
}
static FLYING: Scene = scene!("flying/screen", "flying/k");
static RADIO: Scene = scene!("radio/screen", "radio/k");
static MISSILE: Scene = scene!("missile/screen", "missile/k");
static QUANTUM: Scene = scene!("quantum/screen", "quantum/k");
static NUMBERS: Scene = scene!("numbers/keys", "numbers/off");
static PRESSED: Scene = scene!("numbers/keys", "numbers/on");
static DIALS: &[u8] = include_bytes!("../assets/numbers/dials.jpg");
static WATCH: &[u8] = include_bytes!("../assets/numbers/lights.jpg");

const OFF: [u8; 3] = [0, 0, 0];
const GREEN: [u8; 3] = [40, 230, 110];
const AMBER: [u8; 3] = [255, 130, 20];
const RED: [u8; 3] = [255, 20, 10];
const BLUE: [u8; 3] = [30, 110, 255];

pub enum Stop {
    Leaving,
    Broke(Error),
}
impl From<Error> for Stop {
    fn from(e: Error) -> Stop {
        Stop::Broke(e)
    }
}
type Step<T> = Result<T, Stop>;

fn draw<P: Pipe>(d: &mut Deck<P>, s: &Scene, moving: bool) -> Result<(), Error> {
    d.screen(s.screen, moving)?;
    for (i, k) in s.keys.iter().enumerate() {
        d.key(i, k, moving)?;
    }
    Ok(())
}

/// Asks, keeping the deck awake (and doing `every`, about 20 times a second) until there's an answer.
fn ask<P: Pipe>(d: &mut Option<Deck<P>>, who: &mut dyn Person, r: &mut String, q: &str, mut every: impl FnMut() -> Result<(), Error>) -> Step<bool> {
    who.say(&format!("\n  {q}  (y or n, then Enter; add a note if you like)"));
    loop {
        if who.leaving() {
            return Err(Stop::Leaving);
        }
        match d {
            Some(d) => drop(d.poll(20)?),
            None => std::thread::sleep(Duration::from_millis(20)),
        }
        every()?;
        let Some(a) = who.heard() else { continue };
        let a = a.trim().to_string();
        match a.chars().next().map(|c| c.to_ascii_lowercase()) {
            Some(c @ ('y' | 'n')) => {
                let _ = writeln!(r, "{} {q} {a}", if c == 'y' { "[ok]" } else { "[NO]" });
                return Ok(c == 'y');
            }
            _ => who.say("  Please answer y or n."),
        }
    }
}

fn the_deck<P: Pipe>(d: &mut Option<Deck<P>>, who: &mut dyn Person, r: &mut String) -> Step<()> {
    let k = d.as_mut().expect("a deck");
    let _ = writeln!(r, "Deck firmware: {}", k.firmware);
    who.say(&format!("The deck answers. Its firmware is {}.", k.firmware));
    k.brightness(80)?;
    let t = Instant::now();
    draw(k, &FLYING, false)?;
    let _ = writeln!(r, "A whole page, sent to stay: {} ms", t.elapsed().as_millis());
    for (dial, c) in [(0, BLUE), (1, AMBER)] {
        k.ring(dial, [c; proto::RING])?;
    }
    ask(d, who, r, "Do the screen and all 12 keys show StarScreen's Flying page, sharp and the right way up?", || Ok(()))?;
    ask(d, who, r, "Is the left dial's ring blue and the right one's amber?", || Ok(()))?;

    // Which keys and dials are which.
    let k = d.as_mut().expect("a deck");
    draw(k, &NUMBERS, false)?;
    for dial in 0..2 {
        k.ring(dial, [OFF; proto::RING])?;
    }
    who.say("\nPress every key on the deck, 1 to 12. Each turns green. (Or press Enter here to skip.)");
    let mut seen = [false; 12];
    let mut order = vec![];
    while seen.contains(&false) {
        if who.leaving() {
            return Err(Stop::Leaving);
        }
        if who.heard().is_some() {
            break;
        }
        for e in k.poll(20)? {
            if let Event::Key(i, true) = e {
                order.push(i + 1);
                seen[i] = true;
                k.key(i, PRESSED.keys[i], false)?;
            }
        }
    }
    let _ = writeln!(r, "{} Keys felt: {} of 12, in this order: {order:?}", if seen.contains(&false) { "[NO]" } else { "[ok]" }, seen.iter().filter(|s| **s).count());
    ask(d, who, r, "Did the key you pressed always turn green, and not another one?", || Ok(()))?;

    let k = d.as_mut().expect("a deck");
    k.screen(DIALS, false)?;
    who.say("\nTurn each dial both ways, and press each one. A ring turns green when its dial is done. (Enter to skip.)");
    let mut did = [[false; 3]; 2];
    while did.iter().flatten().any(|x| !x) {
        if who.leaving() {
            return Err(Stop::Leaving);
        }
        if who.heard().is_some() {
            break;
        }
        for e in k.poll(20)? {
            let (dial, what) = match e {
                Event::Turn(d, n) => (d, usize::from(n > 0)),
                Event::Dial(d, true) => (d, 2),
                _ => continue,
            };
            if !did[dial][what] {
                did[dial][what] = true;
                let c = if did[dial].iter().all(|x| *x) { GREEN } else { AMBER };
                k.ring(dial, [c; proto::RING])?;
            }
        }
    }
    let _ = writeln!(r, "{} Dials (left turn, right turn, press): left {:?}, right {:?}", if did.iter().flatten().any(|x| !x) { "[NO]" } else { "[ok]" }, did[0], did[1]);
    let mut at = 0;
    let mut next = Instant::now();
    {
        // A light going round, to see that they're in the order StarScreen thinks.
        who.say("\nA single light now goes round each ring.");
        let mut round = |k: &mut Deck<P>| -> Result<(), Error> {
            if next <= Instant::now() {
                next = Instant::now() + Duration::from_millis(250);
                for dial in 0..2 {
                    let mut c = [OFF; proto::RING];
                    c[at] = BLUE;
                    k.ring(dial, c)?;
                }
                at = (at + 1) % proto::RING;
            }
            Ok(())
        };
        for _ in 0..200 {
            if who.leaving() {
                return Err(Stop::Leaving);
            }
            let k = d.as_mut().expect("a deck");
            k.poll(20)?;
            round(k)?;
        }
    }
    ask(d, who, r, "Did it go round clockwise on both, without jumping about?", || Ok(()))?;

    // How fast it can move. (The same picture each time: nothing flashes.)
    who.say("\nMeasuring how fast the deck takes pictures. It shows the radio page for about ten seconds.");
    let k = d.as_mut().expect("a deck");
    let mut speed = |what: &str, f: &mut dyn FnMut(&mut Deck<P>) -> Result<(), Error>| -> Step<()> {
        let (t, mut n) = (Instant::now(), 0u32);
        while t.elapsed() < Duration::from_secs(4) && n < 400 {
            if who.leaving() {
                return Err(Stop::Leaving);
            }
            f(k)?;
            n += 1;
        }
        let _ = writeln!(r, "Speed, {what}: {:.1} a second", f64::from(n) / t.elapsed().as_secs_f64());
        Ok(())
    };
    speed("the whole deck", &mut |k| draw(k, &RADIO, true))?;
    speed("the screen", &mut |k| k.screen(RADIO.screen, true))?;
    speed("one key", &mut |k| k.key(0, RADIO.keys[0], true))?;
    draw(k, &QUANTUM, false)?;
    ask(d, who, r, "Does the deck now show the quantum tunnel, on the screen and every key?", || Ok(()))?;
    Ok(())
}

fn the_lights<P: Pipe, L: Pipe>(d: &mut Option<Deck<P>>, l: &mut Lights<L>, who: &mut dyn Person, r: &mut String) -> Step<()> {
    let _ = writeln!(r, "Keyboard firmware: {}", l.firmware);
    who.say(&format!("The keyboard answers. Its firmware is {}.", l.firmware));
    if let Some(d) = d {
        d.screen(WATCH, false)?;
    }
    let start = Instant::now();
    let (mut n, mut worst) = (0u32, 0u128);
    let mut show = |l: &mut Lights<L>, f: &Frame| -> Result<(), Error> {
        let t = Instant::now();
        if l.show(f)? {
            n += 1;
            worst = worst.max(t.elapsed().as_millis());
        }
        Ok(())
    };
    who.say("\nThe lights now power up from left to right, over and over.");
    ask(d, who, r, "Does a wave of amber light sweep across the keys and the bar on top, left to right?", || {
        show(l, &sweep(start.elapsed().as_secs_f32() % 2.5 / 1.5))
    })?;
    let mut f = [OFF; proto::LEDS];
    if let Some(k) = proto::led("n") {
        f[k] = [60, 200, 255];
    }
    ask(d, who, r, "Is the N key the only one lit?", || show(l, &f))?;
    let mut f = [[6, 14, 26]; proto::LEDS];
    f[proto::BAR].fill(RED);
    for k in ["lctrl", "space", "f12", "up"].iter().filter_map(|k| proto::led(k)) {
        f[k] = AMBER;
    }
    ask(d, who, r, "Is the bar red, all of it, with Left Ctrl, Space, F12 and the Up arrow amber and the rest dim blue?", || show(l, &f))?;
    if let Some(d) = d.as_mut() {
        draw(d, &MISSILE, false)?;
    }
    ask(d, who, r, "Type a sentence quickly after your y or n. Did every letter come through, without lag?", || {
        let on = start.elapsed().as_millis() % 600 < 300;
        let mut f = [if on { [70, 4, 2] } else { [20, 1, 0] }; proto::LEDS];
        f[proto::BAR].fill(if on { RED } else { [60, 4, 2] });
        show(l, &f)
    })?;
    let _ = writeln!(r, "Light frames: {n} sent in {:.0} s, slowest {worst} ms", start.elapsed().as_secs_f32());
    Ok(())
}

/// `at` 0 to 1 while the wave crosses, more once it has passed.
pub fn sweep(at: f32) -> Frame {
    let mut f = [OFF; proto::LEDS];
    for (i, c) in f.iter_mut().enumerate() {
        let Some(x) = proto::across(i) else { continue };
        let behind = at * 1.15 - x;
        if behind >= 0.0 {
            let glow = (1.0 - behind * 5.0).max(0.0);
            for j in 0..3 {
                c[j] = (f32::from(AMBER[j]) * 0.45 + (255.0 - f32::from(AMBER[j]) * 0.45) * glow) as u8;
            }
        }
    }
    f
}

/// Runs it all. The deck and the lights are each given back whatever happens.
pub fn run<P: Pipe, L: Pipe>(who: &mut dyn Person, deck: Result<Deck<P>, Error>, lights: impl FnOnce() -> Result<Lights<L>, Error>) -> String {
    let mut r = String::new();
    let mut d = match deck {
        Ok(d) => Some(d),
        Err(e) => {
            who.say(&format!("The deck: {e}."));
            let _ = writeln!(r, "[NO] Deck: {e}");
            None
        }
    };
    let mut left = false;
    if d.is_some() {
        match the_deck(&mut d, who, &mut r) {
            Ok(()) => {}
            Err(Stop::Leaving) => left = true,
            Err(Stop::Broke(e)) => {
                who.say(&format!("The deck stopped: {e}."));
                let _ = writeln!(r, "[NO] Deck stopped: {e}");
                d = None;
            }
        }
    }
    if !left {
        who.say("\nNow the keyboard's own lights. This listens for a few seconds first, in case another program has them.");
        // (Taking them waits three seconds: the deck goes back to its logo for a moment, and comes back.)
        match lights() {
            Ok(mut l) => {
                match the_lights(&mut d, &mut l, who, &mut r) {
                    Ok(()) => {}
                    Err(Stop::Leaving) => left = true,
                    Err(Stop::Broke(e)) => {
                        who.say(&format!("The lights stopped: {e}."));
                        let _ = writeln!(r, "[NO] Lights stopped: {e}");
                    }
                }
                let back = l.release();
                let _ = writeln!(r, "Lights given back: {}", back.map_or_else(|e| format!("[NO] {e}"), |()| "yes".into()));
            }
            Err(e) => {
                who.say(&format!("The lights: {e}."));
                let _ = writeln!(r, "[NO] Lights: {e}");
            }
        }
    }
    if let Some(d) = &mut d {
        d.release();
    }
    if left {
        let _ = writeln!(r, "Stopped early.");
    }
    r
}

/// Asks for a word or two, keeping the deck awake.
fn tell<P: Pipe>(d: &mut Deck<P>, who: &mut dyn Person, r: &mut String, q: &str) -> Step<()> {
    who.say(&format!("\n  {q}"));
    loop {
        if who.leaving() {
            return Err(Stop::Leaving);
        }
        if let Some(a) = who.heard() {
            let _ = writeln!(r, "{q} -> {}", a.trim());
            return Ok(());
        }
        d.poll(50)?;
    }
}

/// The second round: which light of the rings is which, and how fast the deck can go on taking pictures.
pub fn second<P: Pipe>(who: &mut dyn Person, mut open: impl FnMut() -> Result<Deck<P>, Error>) -> String {
    let mut r = String::new();
    let mut d = match open() {
        Ok(d) => Some(d),
        Err(e) => {
            who.say(&format!("The deck: {e}."));
            let _ = writeln!(r, "[NO] Deck: {e}");
            return r;
        }
    };
    let _ = writeln!(r, "Deck firmware: {}", d.as_ref().expect("a deck").firmware);
    match rings(&mut d, who, &mut r).and_then(|()| speeds(&mut d, who, &mut r, &mut open)) {
        Ok(()) => {}
        Err(Stop::Leaving) => r += "Stopped early.\n",
        Err(Stop::Broke(e)) => {
            who.say(&format!("The deck stopped: {e}."));
            let _ = writeln!(r, "[NO] Deck stopped: {e}");
        }
    }
    if let Some(d) = &mut d {
        d.release();
    }
    r
}

fn rings<P: Pipe>(d: &mut Option<Deck<P>>, who: &mut dyn Person, r: &mut String) -> Step<()> {
    let k = d.as_mut().expect("a deck");
    k.brightness(80)?;
    draw(k, &FLYING, false)?;
    for (dial, c) in [(0, BLUE), (1, AMBER)] {
        k.ring(dial, [c; proto::RING])?;
    }
    ask(d, who, r, "Is the whole ring around the left dial blue, and the whole right one amber? (Pink, or one color on both: switch off Dynamic Lighting in Windows, under Personalization.)", || Ok(()))?;
    let k = d.as_mut().expect("a deck");
    who.say("\nNow one light at a time. Say which dial and where, like a clock: L12 is the left dial's top, R3 the right dial's right side. Type - if nothing is lit.");
    for at in 0..8 {
        for dial in 0..2 {
            k.ring(dial, [OFF; proto::RING])?;
        }
        k.ring_raw(at, GREEN)?;
        tell(k, who, r, &format!("Light {at}: where is the green one?"))?;
    }
    for dial in 0..2 {
        k.ring(dial, std::array::from_fn(|i| if i == 0 { GREEN } else if i == 1 { RED } else { OFF }))?;
    }
    ask(d, who, r, "Do both dials show green at the top and red on the right (3 o'clock)?", || Ok(())).map(|_| ())
}

fn speeds<P: Pipe>(d: &mut Option<Deck<P>>, who: &mut dyn Person, r: &mut String, open: &mut dyn FnMut() -> Result<Deck<P>, Error>) -> Step<()> {
    who.say("\nNow about two and a half minutes of pictures, at StarScreen's own speeds and then faster. Nothing to do. If the deck stops, this starts it again.");
    // (Name, whole deck or only the screen, milliseconds from one to the next, seconds.)
    for (what, whole, every, secs) in [("whole deck, 8 a second", true, 125, 40), ("screen, 7 a second", false, 150, 30), ("whole deck, 12 a second", true, 83, 40), ("whole deck, flat out", true, 0, 15), ("screen, flat out", false, 0, 20)] {
        who.say(&format!("  {what}..."));
        let (t, mut n, mut worst, mut slow) = (Instant::now(), 0u32, 0u128, 0u32);
        while t.elapsed() < Duration::from_secs(secs) && n < 2000 {
            if who.leaving() {
                return Err(Stop::Leaving);
            }
            let k = d.as_mut().expect("a deck");
            let one = Instant::now();
            let s = if n % 2 == 0 { &RADIO } else { &FLYING };
            let done = if whole { draw(k, s, true) } else { k.screen(s.screen, true) };
            let took = one.elapsed().as_millis();
            n += 1;
            worst = worst.max(took);
            slow += u32::from(took > 250);
            let rest = u64::max(every, 1).saturating_sub(took as u64);
            if let Err(e) = done.and_then(|()| k.poll(rest).map(|_| ())) {
                let _ = writeln!(r, "[NO] {what}: stopped at picture {n}, after {:.1} s: {e}", t.elapsed().as_secs_f32());
                who.say("  It stopped. Starting it again...");
                // Closed before it's opened again.
                *d = None;
                let back = Instant::now();
                loop {
                    match open() {
                        Ok(k) => break *d = Some(k),
                        Err(e) if back.elapsed() > Duration::from_secs(30) => return Err(e.into()),
                        Err(_) if who.leaving() => return Err(Stop::Leaving),
                        Err(_) => std::thread::sleep(Duration::from_millis(500)),
                    }
                }
                let k = d.as_mut().expect("a deck");
                draw(k, &FLYING, false)?;
                let _ = writeln!(r, "  Started again after {:.1} s", back.elapsed().as_secs_f32());
                break;
            }
        }
        let _ = writeln!(r, "{what}: {n} pictures in {:.0} s, slowest {worst} ms, {slow} over 250 ms", t.elapsed().as_secs_f32());
    }
    draw(d.as_mut().expect("a deck"), &QUANTUM, false)?;
    ask(d, who, r, "Does the deck now show the quantum tunnel, on the screen and every key?", || Ok(())).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Fake;

    /// Says yes to everything, and works the deck when asked to.
    struct Me {
        board: Fake,
        said: Vec<String>,
        answers: Vec<&'static str>,
        leave_at: usize,
    }
    impl Person for Me {
        fn say(&mut self, l: &str) {
            let mut b = self.board.0.borrow_mut();
            if l.contains("Press every key") {
                for i in 0..12 {
                    let mut x = vec![1, 0, 12, 0];
                    x.extend((0..12).map(|j| u8::from(i == j)));
                    b.out.push_back(x);
                }
            }
            if l.contains("Turn each dial") {
                for x in [[1, 1, 0], [1, 0xff, 0], [1, 0, 1], [1, 0, 0xff], [0, 1, 0], [0, 0, 1]] {
                    b.out.push_back(vec![1, 3, 3, 0, x[0], x[1], x[2]]);
                }
            }
            if l.contains("where is the green") {
                self.answers.push("L12");
            }
            if l.contains("(y or n") {
                self.answers.push("y all good");
            }
            self.said.push(l.into());
        }
        fn heard(&mut self) -> Option<String> {
            self.answers.pop().map(Into::into)
        }
        fn leaving(&mut self) -> bool {
            self.said.len() >= self.leave_at
        }
    }

    fn go(leave_at: usize) -> (String, Fake, Fake) {
        // (Two devices, as on the real one.)
        let (deck, keyboard) = (Fake::new(), Fake::new());
        let mut me = Me { board: deck.clone(), said: vec![], answers: vec![], leave_at };
        let k = keyboard.clone();
        let r = run(&mut me, Deck::new(deck.clone()), move || Lights::new(k, [1; 4]));
        (r, deck, keyboard)
    }

    #[test]
    fn a_good_keyboard_passes() {
        let (r, d, k) = go(usize::MAX);
        println!("{r}");
        assert!(!r.contains("[NO]"), "{r}");
        assert!(r.contains("Keys felt: 12 of 12") && r.contains("Lights given back: yes"), "{r}");
        assert!(k.0.borrow().frames > 0);
        assert_eq!((d.0.borrow().ours, k.0.borrow().mode, k.0.borrow().open), (false, 1, false));
    }

    /// Leaves as the pictures start, which would take minutes.
    #[test]
    fn the_second_round() {
        let deck = Fake::new();
        let mut me = Me { board: deck.clone(), said: vec![], answers: vec![], leave_at: 14 };
        let r = second(&mut me, || Deck::new(deck.clone()));
        assert!(!r.contains("[NO]") && r.contains("Light 7: where is the green one? -> L12") && r.contains("Stopped early"), "{r}");
        assert!(!deck.0.borrow().ours);
    }

    #[test]
    fn closing_the_window_gives_everything_back() {
        for at in [2, 9, 14] {
            let (r, d, k) = go(at);
            assert!(r.contains("Stopped early"), "{at}: {r}");
            assert_eq!((d.0.borrow().ours, k.0.borrow().mode), (false, 1), "{at}");
        }
    }
}
