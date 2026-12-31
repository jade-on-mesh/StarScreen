//! "Are you sure?": what can't be taken back (ejecting, the self-destruct, jettisoning cargo) is
//! asked about before it's done, however it was said. Only a plain yes, soon after, does it.
//! (On the panels it's asked on the screen: vmfd_ui_pages.c, ui_ask_sure.)

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::voice::Cmd;

/// How long a yes counts for, from when the question was put (saying it takes about two seconds).
const WAIT: Duration = Duration::from_secs(12);
/// The question itself, heard back through the microphone, isn't the command said again.
const ECHO: Duration = Duration::from_secs(4);

/// Words for one of them: the question, and what's said once it's done.
pub struct Ask {
    pub question: &'static str,
    pub done: &'static str,
}

/// What to ask before doing this (None: it's just done).
pub fn about(cmd: &Cmd) -> Option<&'static Ask> {
    const EJECT: Ask = Ask { question: "Are you sure you want to eject?", done: "Ejecting." };
    const DESTRUCT: Ask = Ask { question: "Are you sure you want to trigger the self-destruct?", done: "Self-destruct triggered. Get clear." };
    const JETTISON: Ask = Ask { question: "Are you sure you want to jettison the volatile cargo?", done: "Jettisoning." };
    // Not a danger, a question: she offers to leave quantum in the belt (belts.rs).
    const BELT: Ask = Ask { question: "We're crossing the Aaron Halo. Want me to drop us out there?", done: "You got it. I'll drop us out." };
    let by = |a: &str| match a {
        "v_eject" => Some(&EJECT),
        "v_self_destruct" => Some(&DESTRUCT),
        "v_jettison_volatile_cargo" => Some(&JETTISON),
        _ => None,
    };
    match cmd {
        Cmd::BeltDrop => Some(&BELT),
        Cmd::Action { action, .. } => by(action),
        // The long hold of the exit key is the emergency exit; the short one only gets you up.
        Cmd::Hold { action: "pl_exit", ms } if *ms >= 2000 => Some(&EJECT),
        Cmd::Hold { action, .. } => by(action),
        Cmd::Seq(steps) => steps.iter().find_map(|s| by(s.0)),
        _ => None,
    }
}

#[derive(Clone, Debug)]
struct Pending {
    phrase: &'static str,
    cmd: Cmd,
    at: Instant,
}

/// What's waiting for a yes.
#[derive(Default)]
pub struct Sure(Option<Pending>);

pub static SURE: Mutex<Sure> = Mutex::new(Sure(None));

/// Yes or no pressed on a key (the deck), waiting to be acted on.
pub static PRESSED: Mutex<Option<bool>> = Mutex::new(None);

impl Sure {
    /// Holds a command until it's confirmed. False: it's being asked about this very moment.
    pub fn hold(&mut self, phrase: &'static str, cmd: Cmd, now: Instant) -> bool {
        if self.0.as_ref().is_some_and(|p| p.cmd == cmd && now.duration_since(p.at) < ECHO) {
            return false;
        }
        self.0 = Some(Pending { phrase, cmd, at: now });
        true
    }

    /// The question has only now been said (a companion's voice can take a moment): the time runs from here.
    pub fn asked(&mut self, now: Instant) {
        if let Some(p) = &mut self.0 {
            p.at = now;
        }
    }

    pub fn waiting(&self, now: Instant) -> bool {
        self.0.as_ref().is_some_and(|p| now.duration_since(p.at) < WAIT)
    }

    /// What's being asked about, for a key to answer.
    pub fn about_what(&self, now: Instant) -> Option<&'static str> {
        self.0.as_ref().filter(|p| now.duration_since(p.at) < WAIT).map(|p| p.phrase)
    }

    /// Whether what waits is the answer to a missile (missile.rs): more words mean yes to that.
    pub fn evading(&self, now: Instant) -> bool {
        self.waiting(now) && self.0.as_ref().is_some_and(|p| p.cmd == Cmd::Evade)
    }

    /// The command, if it's still waiting; either way nothing waits after this.
    pub fn take(&mut self, now: Instant) -> Option<(&'static str, Cmd)> {
        self.0.take().filter(|p| now.duration_since(p.at) < WAIT).map(|p| (p.phrase, p.cmd))
    }
}

/// What's said to a no.
pub fn declined(cmd: Option<&Cmd>) -> &'static str {
    if cmd == Some(&Cmd::BeltDrop) { "Okay. I'll tell you when." } else { "Standing down." }
}

/// What the recognisers listen for as an answer. Nothing happens for these unless something waits.
pub const ANSWERS: &[(&str, bool)] = &[
    ("yes", true), ("yes i'm sure", true), ("i'm sure", true), ("confirm", true), ("confirmed", true), ("affirmative", true), ("do it", true), ("yes do it", true),
    ("no", false), ("negative", false), ("cancel", false), ("cancel that", false), ("never mind", false), ("don't", false), ("belay that", false),
];

/// Whether an answer means yes (None: it's neither). Any no in it makes it a no.
pub fn answer(text: &str) -> Option<bool> {
    let t: String = text.to_lowercase().replace('’', "'").chars().map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' }).collect();
    let w: Vec<&str> = t.split_whitespace().collect();
    const NO: &[&str] = &["no", "nope", "nah", "not", "don't", "dont", "negative", "cancel", "never", "nevermind", "stop", "wait", "abort", "belay", "hold", "forget"];
    if w.iter().any(|x| NO.contains(x)) {
        return Some(false);
    }
    const YES: &[&str] = &["yes", "yeah", "yep", "yup", "aye", "affirmative", "confirm", "confirmed", "positive", "absolutely"];
    if w.first().is_some_and(|x| YES.contains(x)) {
        return Some(true);
    }
    let t = w.join(" ");
    const WHOLE: &[&str] = &["i'm sure", "i am sure", "sure", "do it", "just do it", "go ahead", "i'm positive"];
    WHOLE.iter().any(|x| t == *x || t.strip_prefix(x).is_some_and(|r| r == " please" || r == " now")).then_some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::{command_by_text, commands_by_text, companion_commands, grammar_phrases, phrases};

    #[test]
    fn the_drastic_ones_are_asked_about() {
        for t in ["eject", "bail out", "emergency eject", "eject eject eject", "Punch out!", "self destruct", "start the self-destruct sequence", "scuttle the ship", "jettison the volatile cargo", "Could you eject, please?"] {
            let c = command_by_text(t, "computer").unwrap_or_else(|| panic!("{t}: not a command")).1;
            assert!(about(&c).is_some(), "{t}: {c:?} would just be done");
        }
        for t in ["exit seat", "get up", "gear down", "launch missile", "power off", "play the radio"] {
            let c = command_by_text(t, "computer").unwrap_or_else(|| panic!("{t}: not a command")).1;
            assert!(about(&c).is_none(), "{t}");
        }
        assert!(commands_by_text("gear up and eject", "computer").iter().any(|(_, c)| about(c).is_some()));
        // The brain isn't even told of them; asked for in so many words, they need no brain.
        let all = phrases();
        for p in companion_commands() {
            assert!(all.iter().filter(|(q, _)| *q == p).all(|(_, c)| about(c).is_none()), "{p}");
        }
    }

    #[test]
    fn only_a_plain_yes_is_a_yes() {
        for t in ["Yes.", "yeah", "Yes, eject!", "Confirm", "affirmative", "Do it now.", "I'm sure", "Yes, I'm sure."] {
            assert_eq!(answer(t), Some(true), "{t}");
        }
        for t in ["No.", "Yes, no, wait!", "I'm not sure", "don't do it", "Cancel", "Never mind.", "yes... actually no"] {
            assert_eq!(answer(t), Some(false), "{t}");
        }
        for t in ["", "eject", "what?", "gear down", "are you sure you want to eject", "I was just asking"] {
            assert_eq!(answer(t), None, "{t}");
        }
        for (p, yes) in ANSWERS {
            assert_eq!(answer(p), Some(*yes), "{p}");
        }
    }

    #[test]
    fn answers_are_listened_for_but_are_not_commands() {
        let g = grammar_phrases();
        assert!(ANSWERS.iter().all(|(p, y)| g.iter().any(|(q, c)| p == q && *c == Cmd::Sure(*y))));
        // Said to the companion about something else, "yes" is for her.
        assert_eq!(command_by_text("yes", "computer"), None);
        assert_eq!(command_by_text("no", "computer"), None);
    }

    #[test]
    fn a_late_yes_does_nothing() {
        let t = Instant::now();
        let s = |n| t + Duration::from_secs(n);
        let eject = command_by_text("eject", "computer").unwrap().1;
        let mut q = Sure::default();
        assert_eq!(q.take(t), None);
        assert!(q.hold("eject", eject.clone(), t));
        assert!(!q.hold("eject", eject.clone(), s(2)), "her own voice, heard back");
        assert!(q.hold("eject", eject.clone(), s(6)), "said again: asked again");
        assert_eq!(q.take(s(8)), Some(("eject", eject.clone())));
        assert_eq!(q.take(s(8)), None, "once only");
        q.hold("eject", eject.clone(), s(20));
        q.asked(s(24));
        assert!(q.waiting(s(35)));
        assert_eq!(q.take(s(37)), None);
    }
}
