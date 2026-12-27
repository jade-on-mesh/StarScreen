//! Arena Commander, told apart from the universe. The game's log names the rules it's running in
//! nearly every loading line: `gamerules="SC_Default"` is the universe, `"SC_Frontend"` the menu, and
//! every Arena Commander mode starts with `EA_`. What happens there is practice: it doesn't count in
//! your kills, deaths, losses, sessions or career.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

static NOW: AtomicBool = AtomicBool::new(false);

/// Playing Arena Commander right now?
pub fn now() -> bool {
    NOW.load(Ordering::Relaxed)
}

pub fn set(on: bool) {
    if NOW.swap(on, Ordering::Relaxed) != on {
        tracing::info!("{}", if on { "Arena Commander: nothing here counts in your career" } else { "out of Arena Commander" });
    }
}

/// Whether a line's rules are Arena Commander's, if it names any.
pub fn mode_of(line: &str) -> Option<bool> {
    let r = line.split_once("gamerules=\"")?.1.split('"').next()?;
    (!r.is_empty()).then(|| r.starts_with("EA_"))
}

/// When you were in Arena Commander before, from the game's older logs.
#[derive(Default, Serialize, Deserialize)]
pub struct Book {
    read: BTreeSet<String>,
    /// From and to, UTC milliseconds.
    pub spans: Vec<(i64, i64)>,
}

fn file_in(data_dir: &Path) -> PathBuf {
    data_dir.join("arena.json")
}

pub fn load(data_dir: &Path) -> Book {
    std::fs::read(file_in(data_dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn time_of(line: &str) -> Option<i64> {
    let t = line.strip_prefix('<')?.split('>').next()?;
    chrono::DateTime::parse_from_rfc3339(t).ok().map(|t| t.timestamp_millis())
}

/// The spans of Arena Commander in one log.
pub fn spans(text: &str) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    let (mut from, mut last) = (None, 0);
    for l in text.lines() {
        let Some(arena) = mode_of(l) else { continue };
        let Some(t) = time_of(l) else { continue };
        match (arena, from) {
            (true, None) => from = Some(t),
            (false, Some(f)) => {
                out.push((f, t));
                from = None;
            }
            _ => {}
        }
        last = t;
    }
    if let Some(f) = from {
        out.push((f, last));
    }
    out
}

impl Book {
    /// Reads the game's backed-up logs it hasn't yet, and remembers what it found.
    pub fn read_history(&mut self, data_dir: &Path, channel_dirs: &[PathBuf]) {
        let had = self.read.len();
        for p in channel_dirs.iter().filter_map(|d| std::fs::read_dir(d.join("logbackups")).ok()).flatten().flatten().map(|e| e.path()) {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if !name.starts_with("Game") || !name.ends_with(".log") || self.read.contains(&name) {
                continue;
            }
            if let Ok(b) = std::fs::read(&p) {
                self.spans.extend(spans(&String::from_utf8_lossy(&b)));
                self.read.insert(name);
            }
        }
        if self.read.len() != had {
            self.spans.sort_unstable();
            if let Ok(j) = serde_json::to_vec(self) {
                let _ = std::fs::write(file_in(data_dir), j);
            }
        }
    }

    /// Was something that began at `from` and lasted `ms` mostly in Arena Commander?
    pub fn covers(&self, from: i64, ms: i64) -> bool {
        let to = from + ms.max(1);
        let inside: i64 = self.spans.iter().map(|(a, b)| (to.min(*b) - from.max(*a)).max(0)).sum();
        inside * 2 > to - from
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(t: &str, rules: &str) -> String {
        format!("<2026-12-06T{t}.000Z> [Notice] <Channel Created> map=\"megamap\" gamerules=\"{rules}\" hostType=\"Replicant\"\n")
    }

    #[test]
    fn arena_commander_told_from_the_universe() {
        assert_eq!(mode_of(&line("02:46:21", "SC_Frontend")), Some(false));
        assert_eq!(mode_of(&line("02:46:21", "EA_FreeFlight")), Some(true));
        assert_eq!(mode_of("<2026-12-06T02:46:21.131Z> [Notice] <Join PU>"), None);
        let log = [line("02:00:00", "SC_Frontend"), line("02:10:00", "EA_FreeFlight"), line("02:20:00", "EA_FreeFlight"), line("02:30:00", "SC_Frontend"), line("02:31:00", "SC_Default")].concat();
        let b = Book { spans: spans(&log), ..Default::default() };
        assert_eq!(b.spans.len(), 1);
        let (a, z) = b.spans[0];
        assert_eq!(z - a, 20 * 60_000);
        assert!(b.covers(a + 60_000, 300_000));
        // A flight that began as you left it is the universe's.
        assert!(!b.covers(z - 1_000, 300_000));
        assert!(!b.covers(z + 60_000, 300_000));
    }
}
