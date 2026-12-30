//! Night dimming: the panels darker in the evening and brighter in the morning, by this PC's clock.
//! Each panel keeps the brightness it's set to; what's sent is the share of it to use now.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Timelike;
use serde::{Deserialize, Serialize};

/// It changes over half an hour, from the time set.
const FADE: u32 = 30;
const DAY: u32 = 24 * 60;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub on: bool,
    /// Minutes after midnight.
    pub evening: u16,
    pub morning: u16,
    /// Percent of each panel's own brightness.
    pub level: u8,
}

impl Default for Config {
    fn default() -> Self {
        Config { on: false, evening: 20 * 60, morning: 7 * 60, level: 40 }
    }
}

impl Config {
    fn tidy(mut self) -> Config {
        self.evening %= DAY as u16;
        self.morning %= DAY as u16;
        self.level = self.level.clamp(10, 90);
        self
    }

    /// The share of its own brightness a panel uses at that minute of the day, percent.
    fn share(&self, minute: u32) -> u8 {
        let (from, to) = (u32::from(self.evening), u32::from(self.morning));
        if !self.on || from == to {
            return 100;
        }
        let (night, now) = ((to + DAY - from) % DAY, (minute + DAY - from) % DAY);
        // How dark, 0 to FADE: it gets there half an hour after the evening time, or stops at the morning one.
        let dark = now.min(night).min(FADE).saturating_sub(now.saturating_sub(night));
        (100 - (100 - u32::from(self.level)) * dark / FADE) as u8
    }
}

pub static CONFIG: LazyLock<Mutex<Config>> = LazyLock::new(|| Mutex::new(Config::default()));
/// What the panels use now, percent of their own brightness.
pub static SHARE: AtomicU8 = AtomicU8::new(100);
/// The night level, shown for a moment to see how it looks.
static TRY: Mutex<Option<Instant>> = Mutex::new(None);

fn file(d: &Path) -> PathBuf {
    d.join("night.json")
}

pub fn init(d: &Path) {
    let c: Config = std::fs::read(file(d)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    *CONFIG.lock().expect("night") = c.tidy();
}

pub fn save(d: &Path, c: Config) -> Result<()> {
    let c = c.tidy();
    std::fs::create_dir_all(d)?;
    std::fs::write(file(d), serde_json::to_vec_pretty(&c)?)?;
    *CONFIG.lock().expect("night") = c;
    Ok(())
}

/// Shows the night level for four seconds.
pub fn show() {
    *TRY.lock().expect("night") = Some(Instant::now() + Duration::from_secs(4));
}

pub fn tick() {
    let c = CONFIG.lock().expect("night").clone();
    let trying = TRY.lock().expect("night").is_some_and(|t| t > Instant::now());
    let now = chrono::Local::now();
    let share = if trying { c.level } else { c.share(now.hour() * 60 + now.minute()) };
    SHARE.store(share, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn darker_in_the_evening_brighter_in_the_morning() {
        let c = Config { on: true, ..Default::default() };
        let at = |h: u32, m: u32| c.share(h * 60 + m);
        assert_eq!([at(12, 0), at(19, 59), at(20, 0), at(20, 15), at(20, 30), at(0, 0), at(7, 0), at(7, 15), at(7, 30)], [100, 100, 100, 70, 40, 40, 40, 70, 100]);
        // Someone who sleeps by day, and a night shorter than its own fading.
        let d = Config { on: true, evening: 9 * 60, morning: 17 * 60, level: 20 };
        assert_eq!([d.share(8 * 60), d.share(12 * 60), d.share(18 * 60)], [100, 20, 100]);
        let s = Config { on: true, evening: 60, morning: 75, level: 40 };
        assert_eq!([s.share(60), s.share(75), s.share(90), s.share(200)], [100, 70, 100, 100]);
        assert_eq!(Config::default().share(0), 100);
        assert_eq!(Config { on: true, evening: 60, morning: 60, level: 40 }.share(90), 100);
        for m in 0..DAY {
            let (a, b) = (i32::from(c.share(m)), i32::from(c.share((m + 1) % DAY)));
            assert!((40..=100).contains(&a) && (a - b).abs() <= 2, "{m}: {a} {b}");
        }
    }
}
