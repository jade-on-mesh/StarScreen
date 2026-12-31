//! The radio: an internet (Shoutcast/Icecast, MP3 or AAC) station, The People's Radio of Levski by
//! default (stations.rs has the others), played through this PC's speakers or a panel's own speaker. "Computer, play the radio", "stop the
//! radio", "turn it up", "turn it down". It turns itself down while the companion talks.
//!
//! The bridge decodes the stream here. For a panel it is mixed down to 16 kHz mono and sent as
//! μ-law in 25 ms AUDIO messages, which the panel buffers a quarter-second of and plays through its
//! speaker with its own sounds.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const DEFAULT_URL: &str = "https://us1.streamingpulse.com/ssl/7058";
pub const DEFAULT_NAME: &str = "The People's Radio of Levski";
pub const DEFAULT_LOGO: &str = "https://thepeoplesradio.space/touch-ipad-ret.png";
/// The station's web player (an AIO radio player): it says what's playing with the station's own
/// picture for it ("tmp/images/the.people.s.radio.news.jpg"), the one its listeners see.
pub const DEFAULT_PLAYER: &str = "https://us7.streamingpulse.com/4232/";
pub const DEFAULT_PLAYER_CHANNEL: &str = "TPR";
/// Samples a second of the panel stream, and per AUDIO message (25 ms).
pub const PANEL_RATE: u32 = 16000;
const PANEL_FRAME: usize = 400;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub url: String,
    pub name: String,
    /// A picture to show when a track has no cover art of its own (the station's logo).
    pub logo: String,
    /// "windows" (this PC's sound output) or "panel" (the speaker of a panel that has one).
    pub output: String,
    pub volume: u8,
    /// The panels' waveform: "bars" (big bars, the last second or so) or "fine" (thin lines,
    /// zoomed out over the last few seconds).
    pub wave: String,
    /// The station's web player, for its pictures of each track (empty: none). Used only with
    /// the stream it was set for.
    pub player: String,
    pub player_channel: String,
    /// The station picked last (stations.rs's key, or "own" for the address above): what Play starts.
    pub station: String,
    /// Tell The People's Radio when you land at Levski, and who a song is for (hail.rs).
    pub hail: bool,
    /// Your crew, for "play Andromedik for my crew".
    pub crew: String,
}

impl Settings {
    /// Whether the address is one you set yourself.
    pub fn has_own(&self) -> bool {
        self.url != DEFAULT_URL && !self.url.is_empty()
    }
    /// The station Play starts: the one picked last, else your own, else The People's Radio.
    pub fn current(&self) -> &'static str {
        match crate::stations::by_key(&self.station) {
            Some(s) => s.key,
            None if self.has_own() => crate::stations::OWN,
            None => crate::stations::STATIONS[0].key,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            url: DEFAULT_URL.into(),
            name: DEFAULT_NAME.into(),
            logo: DEFAULT_LOGO.into(),
            output: "windows".into(),
            volume: 60,
            wave: "bars".into(),
            player: DEFAULT_PLAYER.into(),
            player_channel: DEFAULT_PLAYER_CHANNEL.into(),
            station: String::new(),
            hail: false,
            crew: String::new(),
        }
    }
}

/// The panels' styles for the radio page, by name in radio.json, in the order a tap goes through
/// them: big bars, a DJ deck's waveform, a 32-band equaliser, and one of 64 bands in the colours of
/// the rainbow or of the cover, and one of 128 in soft ones.
pub const WAVES: [&str; 6] = ["bars", "fine", "eq", "rainbow", "cover", "pastel"];
static WAVE: AtomicU8 = AtomicU8::new(0);

/// The style's number, as the panels know it.
pub fn wave_style() -> u8 {
    WAVE.load(Ordering::Relaxed)
}
fn wave_at(name: &str) -> u8 {
    WAVES.iter().position(|w| *w == name).unwrap_or(0) as u8
}
/// The bands the style shows, 0 for a waveform.
fn eq_wide() -> usize {
    match wave_style() { 2 => EQ_BANDS, 3 | 4 => 2 * EQ_BANDS, 5 => 4 * EQ_BANDS, _ => 0 }
}

fn settings_file(data_dir: &Path) -> PathBuf {
    data_dir.join("radio.json")
}

pub fn load(data_dir: &Path) -> Settings {
    let s = load_file(data_dir);
    WAVE.store(wave_at(&s.wave), Ordering::Relaxed);
    s
}

fn load_file(data_dir: &Path) -> Settings {
    let s: Settings = std::fs::read(settings_file(data_dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    VOLUME.store(s.volume.min(100), Ordering::Relaxed);
    AT.store(crate::stations::place(s.current()), Ordering::Relaxed);
    HAS_OWN.store(s.has_own(), Ordering::Relaxed);
    s
}

pub fn save(data_dir: &Path, s: &Settings) -> Result<()> {
    AT.store(crate::stations::place(s.current()), Ordering::Relaxed);
    HAS_OWN.store(s.has_own(), Ordering::Relaxed);
    WAVE.store(wave_at(&s.wave), Ordering::Relaxed);
    std::fs::create_dir_all(data_dir)?;
    std::fs::write(settings_file(data_dir), serde_json::to_vec_pretty(s)?)?;
    Ok(())
}

pub static PLAYING: AtomicBool = AtomicBool::new(false);
static RUN: AtomicU64 = AtomicU64::new(0);
pub static VOLUME: AtomicU8 = AtomicU8::new(60);
/// The companion is speaking: the radio goes quiet under it.
pub static DUCK: AtomicBool = AtomicBool::new(false);
/// What the station says it's playing, and the panels' output while it goes there.
pub static TITLE: Mutex<String> = Mutex::new(String::new());
pub static ERROR: Mutex<String> = Mutex::new(String::new());
pub static TO_PANEL: AtomicBool = AtomicBool::new(false);
/// The panel stream: (sequence number of the first frame, frames), the last second or so.
pub static PANEL_AUDIO: Mutex<(u64, VecDeque<Vec<u8>>)> = Mutex::new((0, VecDeque::new()));

/// The station's name as it gives it (icy-name), else the settings'.
pub static STATION: Mutex<String> = Mutex::new(String::new());

/// The radio's sound in 25 ms bars, each with when it reaches the speakers: (bar, level 0-63,
/// low/mid/high levels 0-63, at).
static LEVELS: Mutex<VecDeque<(u64, u8, [u8; 3], Instant)>> = Mutex::new(VecDeque::new());
/// The equaliser's bands (0-63) of each bar, by bar number, while an equaliser is shown.
static EQ: Mutex<VecDeque<(u64, Vec<u8>)>> = Mutex::new(VecDeque::new());
pub const EQ_BANDS: usize = 32;
const FFT_N: usize = 1024;
/// The 64 bands' lows are too close together for that: they get this many samples.
const FFT_LOWS: usize = 4096;
const BAR_SAMPLES_MS: u64 = 25;
static WAVE_EPOCH: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);

/// What a bar adds up as it comes in: all of the sound, and its lows, mids and highs (split by
/// two simple filters, at about 200 Hz and 2.5 kHz, as a DJ deck's three-band waveform shows).
#[derive(Default)]
struct Acc {
    n: usize,
    all: f64,
    band: [f64; 3],
    lp_lo: f64,
    lp_hi: f64,
    /// The last FFT_LOWS samples (mono), for the equaliser.
    hist: Vec<f32>,
    hist_at: usize,
}

/// An in-place radix-2 FFT (re, im), n a power of two.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        let (wr, wi) = (ang.cos(), ang.sin());
        for i in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (i + k, i + k + len / 2);
                let (tr, ti) = (re[b] * cr - im[b] * ci, re[b] * ci + im[b] * cr);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let nc = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = nc;
            }
        }
        len <<= 1;
    }
}

/// The power in each of the FFT's bins, over the last `n` samples of a ring whose oldest is at `at`.
fn power(hist: &[f32], at: usize, n: usize) -> Vec<f32> {
    let mut re = vec![0f32; n];
    let mut im = vec![0f32; n];
    for i in 0..n {
        let w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (n - 1) as f32).cos();
        re[i] = hist[(at + hist.len() - n + i) % hist.len()] / 32768.0 * w;
    }
    fft(&mut re, &mut im);
    // (A full-scale sine reads 1: the window halves its height, and n/4 its sum.)
    let full = (n as f32 / 4.0) * (n as f32 / 4.0);
    re.iter().zip(&im).take(n / 2).map(|(a, b)| (a * a + b * b) / full).collect()
}

/// `bands` bands of the last samples: log-spaced from 40 Hz to 16 kHz, each in dB from -54
/// (nothing) to 0 (full scale) as 0-63. With more than 32 the lows come from a longer stretch, which tells
/// close notes apart; the highs from a short one, which keeps a hat or a snare sharp.
fn eq_bands(hist: &[f32], at: usize, rate: u32, bands: usize) -> Vec<u8> {
    let short = power(hist, at, FFT_N);
    let long = if bands > EQ_BANDS && hist.len() >= FFT_LOWS { power(hist, at, FFT_LOWS) } else { Vec::new() };
    let hz = |p: &[f32]| rate as f32 / (2 * p.len()) as f32;
    let (lo, hi) = (40f32, 16000f32.min(rate as f32 / 2.0 - hz(&short)));
    (0..bands)
        .map(|k| {
            let f = |k: usize| lo * (hi / lo).powf(k as f32 / bands as f32);
            let (f0, f1) = (f(k), f(k + 1));
            let p = if long.is_empty() || f1 - f0 > 1.5 * hz(&short) { &short } else { &long };
            let bin = hz(p);
            let sum = if long.is_empty() || f1 - f0 > 1.5 * bin {
                let (b0, b1) = ((f0 / bin) as usize, ((f1 / bin) as usize).max((f0 / bin) as usize + 1));
                p[b0.max(1)..b1.clamp(b0.max(1), p.len())].iter().sum::<f32>()
            } else {
                // Narrower than what the FFT tells apart: read between its bins, so neighbours differ.
                let x = ((f0 + f1) / 2.0 / bin).clamp(1.0, (p.len() - 2) as f32);
                let (i, t) = (x as usize, x.fract());
                p[i] * (1.0 - t) + p[i + 1] * t
            };
            // Twice as many bands have half as much in each: 64 or 128 stand as tall as 32.
            let db = 10.0 * (sum + 1e-12).log10() + 3.0 * (bands as f32 / EQ_BANDS as f32).log2();
            (((db + 54.0) / 54.0).clamp(0.0, 1.0) * 63.0) as u8
        })
        .collect()
}

/// A band's level for the panels: square-rooted like the main level, `k` evening out how loud
/// each band usually is in music.
fn band_level(e: f64, n: usize, k: f64) -> u8 {
    let rms = (e / n.max(1) as f64).sqrt() / 32768.0;
    ((rms * k).sqrt().min(1.0) * 63.0) as u8
}

/// Notes the bars of `pcm` (interleaved) that will be heard `delay` from now.
fn note_levels(pcm: &[i16], channels: usize, rate: u32, delay: Duration, bars: &mut u64, acc: &mut Acc) {
    let per_bar = (rate as u64 * BAR_SAMPLES_MS / 1000) as usize;
    let ch = channels.max(1);
    let frames = pcm.len() / ch;
    let now = Instant::now();
    let (a_lo, a_hi) = {
        let dt = 1.0 / rate.max(1) as f64;
        let a = |fc: f64| dt / (dt + 1.0 / (2.0 * std::f64::consts::PI * fc));
        (a(200.0), a(2500.0))
    };
    let mut q = LEVELS.lock().expect("radio levels");
    for f in 0..frames {
        let v = pcm[f * ch] as f64;
        // Both channels for the bands (mono), the first for the level as before.
        let m = pcm[f * ch..f * ch + ch].iter().map(|&x| x as f64).sum::<f64>() / ch as f64;
        if acc.hist.len() != FFT_LOWS {
            acc.hist = vec![0.0; FFT_LOWS];
            acc.hist_at = 0;
        }
        acc.hist[acc.hist_at] = m as f32;
        acc.hist_at = (acc.hist_at + 1) % FFT_LOWS;
        acc.lp_lo += a_lo * (m - acc.lp_lo);
        acc.lp_hi += a_hi * (m - acc.lp_hi);
        let (lo, mid, hi) = (acc.lp_lo, acc.lp_hi - acc.lp_lo, m - acc.lp_hi);
        acc.all += v * v;
        acc.band[0] += lo * lo;
        acc.band[1] += mid * mid;
        acc.band[2] += hi * hi;
        acc.n += 1;
        if acc.n >= per_bar {
            let rms = (acc.all / acc.n as f64).sqrt() / 32768.0;
            // Music sits loud: a gentle curve so the quiet parts still move.
            let lvl = ((rms * 2.2).sqrt().min(1.0) * 63.0) as u8;
            // Weighted alike, as the ear hears them (highs a little up: they're thin in music), so the
            // lows lead on a kick and the highs only show through on hats and cymbals.
            let bands = [band_level(acc.band[0], acc.n, 2.2), band_level(acc.band[1], acc.n, 2.2), band_level(acc.band[2], acc.n, 4.4)];
            let at = now + delay.saturating_sub(Duration::from_micros(((frames - f) as u64) * 1_000_000 / rate as u64));
            // Bars are numbered by when they're heard (25 ms steps since StarScreen started), so the
            // count only ever runs forward with the clock, across stops and starts: the panels
            // keep the timeline they set at the first bar, and a radio started again showed none.
            let b = (at.saturating_duration_since(*WAVE_EPOCH).as_millis() as u64 / BAR_SAMPLES_MS).max(*bars);
            q.push_back((b, lvl, bands, at));
            let wide = eq_wide();
            if wide > 0 {
                let mut e = EQ.lock().expect("radio eq");
                e.push_back((b, eq_bands(&acc.hist, acc.hist_at, rate, wide)));
                while e.len() > 400 {
                    e.pop_front();
                }
            }
            *bars = b + 1;
            acc.n = 0;
            acc.all = 0.0;
            acc.band = [0.0; 3];
        }
    }
    while q.len() > 400 {
        q.pop_front();
    }
}

/// For the panels: (ms into the radio's bars at the speakers now, "<bar>,<levels from it>",
/// "<bar>,<low mid high for each of the next 18 bars>").
pub fn wave_now() -> Option<(i32, String, String)> {
    if !PLAYING.load(Ordering::Relaxed) {
        return None;
    }
    let now = Instant::now();
    let q = LEVELS.lock().ok()?;
    let at = q.iter().rposition(|(_, _, _, t)| *t <= now)?;
    let (bar, _, _, t) = q[at];
    let ms = bar * BAR_SAMPLES_MS + now.duration_since(t).as_millis().min(BAR_SAMPLES_MS as u128) as u64;
    let levels: String = q.iter().skip(at).take(48).map(|(_, l, _, _)| (b'0' + l.min(&63)) as char).collect();
    let bands: String = q.iter().skip(at).take(18).flat_map(|(_, _, b, _)| b.map(|x| (b'0' + x.min(63)) as char)).collect();
    Some((ms as i32, format!("{bar},{levels}"), format!("{bar},{bands}")))
}

/// For the panels: the equaliser's bands at the speakers now ('0'-'o' each), when shown; with 64
/// or 128, 32 at a time from the lowest.
pub fn eq_now() -> Option<Vec<String>> {
    if !PLAYING.load(Ordering::Relaxed) || eq_wide() == 0 {
        return None;
    }
    let now = Instant::now();
    let bar = {
        let q = LEVELS.lock().ok()?;
        let at = q.iter().rposition(|(_, _, _, t)| *t <= now)?;
        q[at].0
    };
    let e = EQ.lock().ok()?;
    // (Bars from before the style was changed have the other number of bands.)
    let (_, v) = e.iter().rev().find(|(b, v)| *b <= bar && v.len() == eq_wide())?;
    Some(v.chunks(EQ_BANDS).map(|v| v.iter().map(|x| (b'0' + x.min(&63)) as char).collect()).collect())
}

/// The colours of a picture for the equaliser, "RRGGBB" each: up to four that
/// stand out in it, the darkest first, each bright enough to see on a dark panel.
fn colours_of(px: &[u16]) -> String {
    // Its hues, each by how much there is of it and how strong.
    let mut hue = [(0f32, [0f32; 3]); 24];
    let mut grey = 0f32;
    for &p in px {
        let c = [f32::from(p >> 11) / 31.0, f32::from(p >> 5 & 63) / 63.0, f32::from(p & 31) / 31.0];
        let (h, s, v) = hsv(c);
        let w = s * s * v;
        if s < 0.2 {
            grey += v * v * 0.12;
        }
        if v > 0.15 {
            let e = &mut hue[(h * 24.0) as usize % 24];
            e.0 += w;
            for (a, x) in e.1.iter_mut().zip(c) {
                *a += w * x;
            }
        }
    }
    let all: f32 = hue.iter().map(|h| h.0).sum::<f32>() + grey;
    let mut left: Vec<(usize, f32)> = hue.iter().enumerate().map(|(i, h)| (i, h.0)).collect();
    left.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut picked: Vec<(usize, [f32; 3])> = Vec::new();
    for (i, w) in left {
        // Not a trace of a colour, and none next to one taken.
        if w > all * 0.04 && w > 0.0 && picked.len() < 4 && picked.iter().all(|p| (p.0 as i32 - i as i32).rem_euclid(24).min((i as i32 - p.0 as i32).rem_euclid(24)) > 1) {
            picked.push((i, hue[i].1.map(|x| x / hue[i].0)));
        }
    }
    let mut out: Vec<[f32; 3]> = picked.iter().map(|p| {
        let (h, s, v) = hsv(p.1);
        rgb(h, s.clamp(0.45, 0.9), v.max(0.8))
    }).collect();
    let light = |c: &[f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
    match out.len() {
        0 => out = vec![[0.55, 0.6, 0.7], [0.95, 0.96, 1.0]],   // a grey picture: silver
        // One colour: from a deeper to a lighter one of it.
        1 => {
            let (h, s, _) = hsv(out[0]);
            out = vec![rgb(h, s, 0.8), rgb((h + 0.04) % 1.0, s * 0.45, 1.0)];
        }
        _ if grey > all * 0.35 => out.push([1.0, 1.0, 1.0]),
        _ => {}
    }
    out.sort_by(|a, b| light(a).total_cmp(&light(b)));
    out.truncate(5);
    out.iter().map(|c| c.iter().map(|x| format!("{:02X}", (x.clamp(0.0, 1.0) * 255.0).round() as u8)).collect::<String>()).collect()
}
fn hsv(c: [f32; 3]) -> (f32, f32, f32) {
    let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = hi - lo;
    let h = if d <= 0.0 { 0.0 } else if hi == c[0] { ((c[1] - c[2]) / d).rem_euclid(6.0) } else if hi == c[1] { (c[2] - c[0]) / d + 2.0 } else { (c[0] - c[1]) / d + 4.0 };
    (h / 6.0, if hi > 0.0 { d / hi } else { 0.0 }, hi)
}
fn rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    [5.0f32, 3.0, 1.0].map(|n| {
        let k = (n + h * 6.0) % 6.0;
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    })
}

/// The cover's colours for the panels, worked out once for each picture; None without one.
pub fn cover_colours() -> Option<String> {
    static KEPT: Mutex<(i32, String)> = Mutex::new((0, String::new()));
    let art = ART.lock().expect("radio art").clone().filter(|_| wave_style() == 4)?;
    let mut k = KEPT.lock().expect("cover colours");
    if k.0 != art.rev || k.1.is_empty() {
        *k = (art.rev, colours_of(&art.px));
    }
    Some(k.1.clone())
}

/// The cover art for the track playing (picture kind 6), when found.
pub static ART: Mutex<Option<std::sync::Arc<crate::planet::PlanetTex>>> = Mutex::new(None);
static ART_REV: AtomicU64 = AtomicU64::new(0);
const ART_SIZE: usize = 160;

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>().split_whitespace().map(str::to_owned).collect()
}

/// Half the words of `want` in `got`, at least.
fn fits(want: &str, got: &str) -> bool {
    let w = words(want);
    let g = words(got);
    !w.is_empty() && w.iter().filter(|x| g.contains(x)).count() * 2 >= w.len()
}

/// The station's own programme ("The People's Radio - SpaceWeather"): its artist is the station.
pub fn station_segment(title: &str, station: &str) -> bool {
    title.split_once(" - ").is_some_and(|(artist, _)| {
        let a = words(artist);
        let st = words(station);
        a.len() >= 2 && a.iter().all(|w| st.contains(w))
    })
}

/// "Artist - Title": its album cover from Apple's public search, only when artist and title both match.
fn itunes_art(agent: &ureq::Agent, title: &str) -> Option<String> {
    let (artist, track) = title.split_once(" - ")?;
    let r: serde_json::Value = agent
        .get("https://itunes.apple.com/search")
        .query("term", &format!("{artist} {track}"))
        .query("entity", "song")
        .query("limit", "5")
        .call()
        .ok()?
        .into_json()
        .ok()?;
    r["results"].as_array()?.iter().find_map(|x| {
        let (a, t) = (x["artistName"].as_str()?, x["trackName"].as_str()?);
        (fits(artist, a) && fits(track, t)).then(|| x["artworkUrl100"].as_str().map(|u| u.replace("100x100bb", "300x300bb")))?
    })
}

fn picture(agent: &ureq::Agent, url: &str) -> Option<crate::planet::PlanetTex> {
    let mut bytes = Vec::new();
    agent.get(url).call().ok()?.into_reader().take(4_000_000).read_to_end(&mut bytes).ok()?;
    decode_art(&bytes)
}

/// The middle square of a picture, `n` pixels across, each the average of those it stands for.
pub fn square(px: &[u16], w: usize, h: usize, n: usize) -> Vec<u16> {
    let side = w.min(h);
    let (x0, y0) = ((w - side) / 2, (h - side) / 2);
    let mut out = Vec::with_capacity(n * n);
    for y in 0..n {
        let (ya, yb) = (y * side / n, ((y + 1) * side / n).max(y * side / n + 1));
        for x in 0..n {
            let (xa, xb) = (x * side / n, ((x + 1) * side / n).max(x * side / n + 1));
            let (mut r, mut g, mut b, mut c) = (0u32, 0u32, 0u32, 0u32);
            for sy in ya..yb {
                for p in &px[(y0 + sy) * w + x0 + xa..(y0 + sy) * w + x0 + xb] {
                    r += u32::from(p >> 11);
                    g += u32::from(p >> 5 & 63);
                    b += u32::from(p & 31);
                    c += 1;
                }
            }
            out.push((((r + c / 2) / c) << 11 | ((g + c / 2) / c) << 5 | ((b + c / 2) / c)) as u16);
        }
    }
    out
}

pub fn decode_art(bytes: &[u8]) -> Option<crate::planet::PlanetTex> {
    let (w, h, px) = crate::placepics::fit_rgb565(bytes, 640, 640).ok()?;
    // Square, the middle of it, ART_SIZE across; and finer, when the cover is.
    let (w, h) = (w as usize, h as usize);
    let out = square(&px, w, h, ART_SIZE);
    let at = |rev: i32, n: usize, px: Vec<u16>| crate::planet::PlanetTex { kind: 6, rev, w: n as u16, h: n as u16, lat0: 0.0, lon0: 0.0, dlat: 0.0, dlon: 0.0, px: std::sync::Arc::new(px), hd: None };
    let side = w.min(h).min(480);
    let fine = (side > ART_SIZE * 5 / 4).then(|| at(0, side, square(&px, w, h, side)));
    // Numbered on from the clock, not from 1: a panel that kept a cover from before StarScreen
    // restarted must never take a new cover's number for the old one (it showed the wrong cover).
    static BASE: std::sync::LazyLock<u64> = std::sync::LazyLock::new(|| {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_secs() % 1_000_000_000)
    });
    let rev = (*BASE + ART_REV.fetch_add(1, Ordering::Relaxed) + 1) as i32;
    Some(at(rev, ART_SIZE, out).with_hd(fine))
}

/// The Shoutcast 2 server behind a stream address: "https://host/ssl/7058" (a TLS proxy in front of
/// port 7058) or "http://host:8000/stream" -> "http://host:PORT".
pub fn dnas_base(url: &str) -> Option<String> {
    let rest = url.split("://").nth(1)?;
    let (hostport, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = hostport.split(':').next()?;
    if let Some(port) = path.strip_prefix("ssl/").and_then(|p| p.split('/').next()).filter(|p| p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty()) {
        return Some(format!("http://{host}:{port}"));
    }
    hostport.contains(':').then(|| format!("http://{hostport}"))
}

/// The station's web player's picture for the track playing: its "image" when the artist and
/// title are the ones playing and it isn't the player's stand-in (default.jpg).
fn player_art(agent: &ureq::Agent, player: &str, channel: &str, title: &str) -> Option<crate::planet::PlanetTex> {
    let base = if player.ends_with('/') { player.to_owned() } else { format!("{player}/") };
    let r: serde_json::Value = agent.get(&base).query("c", channel).call().ok()?.into_json().ok()?;
    let url = player_image(&r, title)?;
    picture(agent, &format!("{base}{url}"))
}

/// What The People's Radio is playing, from its web player.
pub fn default_now() -> Option<String> {
    let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(8)).timeout_read(Duration::from_secs(15)).build();
    let r: serde_json::Value = agent.get(DEFAULT_PLAYER).query("c", DEFAULT_PLAYER_CHANNEL).call().ok()?.into_json().ok()?;
    let (artist, title) = (r["artist"].as_str()?.trim(), r["title"].as_str()?.trim());
    (!artist.is_empty() && !title.is_empty()).then(|| format!("{artist} - {title}"))
}

/// The image path the player's answer gives for `title` ("Artist - Title"), if it's a real one.
fn player_image(r: &serde_json::Value, title: &str) -> Option<String> {
    let (artist, track) = (r["artist"].as_str()?, r["title"].as_str()?);
    if words(&format!("{artist} - {track}")) != words(title) {
        return None;
    }
    let img = r["image"].as_str()?.trim_start_matches('/');
    let file = img.rsplit('/').next().unwrap_or(img);
    (!img.is_empty() && !img.starts_with("http") && !file.starts_with("default.")).then(|| img.to_owned())
}

/// The Base's own cover for the track playing, from what its web player shows (thebase.sc).
fn the_base_art(agent: &ureq::Agent, title: &str) -> Option<crate::planet::PlanetTex> {
    let now: serde_json::Value = agent.get("https://thebase.sc/api/data/thebase.json").call().ok()?.into_json().ok()?;
    let playing = format!("{} - {}", now["artist"].as_str()?, now["title"].as_str()?);
    (words(&playing) == words(title)).then(|| picture(agent, "https://thebase.sc/api/data/albumart.jpg")).flatten()
}

/// Star Citizen Radio's cover for the track playing, from what Live365 lists for it.
fn live365_art(agent: &ureq::Agent, title: &str) -> Option<crate::planet::PlanetTex> {
    let now: serde_json::Value = agent.get("https://api.live365.com/station/a31263").call().ok()?.into_json().ok()?;
    picture(agent, &live365_image(&now["current-track"], title)?)
}

/// The picture Live365 gives for `title`, if it's the one playing and not its blank stand-in.
fn live365_image(t: &serde_json::Value, title: &str) -> Option<String> {
    let playing = crate::stations::tidy_title("scr", &format!("{} - {}", t["artist"].as_str()?, t["title"].as_str()?));
    let art = t["art"].as_str()?;
    (words(&playing) == words(title) && art.starts_with("https://") && !art.contains("blankart")).then(|| art.to_owned())
}

/// The cover the station itself sends for the track playing (Shoutcast 2's /playingart), if any.
fn station_art(agent: &ureq::Agent, base: &str, which: &str) -> Option<crate::planet::PlanetTex> {
    let r = agent.get(&format!("{base}/{which}")).query("sid", "1").call().ok()?;
    if !r.content_type().starts_with("image/") && r.header("content-length").is_some_and(|l| l.trim() == "0") {
        return None;
    }
    let mut bytes = Vec::new();
    r.into_reader().take(4_000_000).read_to_end(&mut bytes).ok()?;
    if bytes.len() < 64 {
        return None;
    }
    decode_art(&bytes)
}

/// Finds the art for each new title (in the background): the station's own cover for the track,
/// else the album's from Apple's search, else the station's logo.
fn art_for(title: String, s: &Settings, run: u64) {
    let built_in = crate::stations::by_key(&s.station).map(|b| b.logo);
    let (logo, url) = (s.logo.clone(), s.url.clone());
    let the_base = s.station == "thebase";
    let live365 = s.station == "scr";
    let no_art = matches!(s.station.as_str(), "str" | "scr");
    // The web player goes with the stream it was set for (the default station's, unless changed).
    let player = (!s.player.is_empty() && (s.url == DEFAULT_URL || s.player != DEFAULT_PLAYER)).then(|| (s.player.clone(), s.player_channel.clone()));
    std::thread::spawn(move || {
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(8)).timeout_read(Duration::from_secs(15)).build();
        // (STR's and Live365's servers send no pictures: don't wait for them.)
        let base = dnas_base(&url).filter(|_| !no_art);
        // The station's own picture for the track: its web player's, else the stream server's.
        // Both can come a moment after the title (the player looks every few seconds): look three times.
        let mut pic = None;
        if player.is_some() || base.is_some() || the_base || live365 {
            for wait in [1500u64, 6000, 8000] {
                std::thread::sleep(Duration::from_millis(wait));
                if *TITLE.lock().expect("radio") != title || RUN.load(Ordering::Relaxed) != run {
                    return;
                }
                pic = if the_base { the_base_art(&agent, &title) } else if live365 { live365_art(&agent, &title) } else { None }.or_else(|| player.as_ref().and_then(|(p, c)| player_art(&agent, p, c, &title))).or_else(|| base.as_ref().and_then(|b| station_art(&agent, b, "playingart")));
                if pic.is_some() {
                    break;
                }
            }
        }
        // A cover of the song comes before any picture of the station's, which is only for when
        // there's no cover (Jade's call, 2026-12-26).
        let pic = pic
            .or_else(|| {
                // The station's own shows have no album: their picture is the station's.
                let own = station_segment(&title, &STATION.lock().expect("radio"));
                (!own).then(|| itunes_art(&agent, &title).and_then(|u| picture(&agent, &u))).flatten()
            })
            .or_else(|| built_in.and_then(decode_art))
            .or_else(|| base.as_deref().and_then(|b| station_art(&agent, b, "streamart")))
            .or_else(|| (!logo.is_empty()).then(|| picture(&agent, &logo)).flatten());
        // Still the same track?
        if *TITLE.lock().expect("radio") == title && RUN.load(Ordering::Relaxed) == run {
            *ART.lock().expect("radio art") = pic.map(std::sync::Arc::new);
        }
    });
}

/// The boards whose panel has a speaker the radio can play through.
pub fn has_speaker(board: &str) -> bool {
    matches!(board, "crow35" | "crow50" | "crow70" | "cyd28" | "cyd40")
}

/// For the panels' row of logos: the station picked, by its place in the list, and whether you
/// have one of your own on it.
pub static AT: AtomicU8 = AtomicU8::new(0);
pub static HAS_OWN: AtomicBool = AtomicBool::new(false);

/// Plays the station picked last.
pub fn play(data_dir: &Path) {
    let key = load(data_dir).current();
    play_station(data_dir, key);
}

/// "Play the radio": The People's Radio, or the station you set yourself in its place.
pub fn play_default(data_dir: &Path) {
    let own = load(data_dir).has_own();
    play_station(data_dir, if own { crate::stations::OWN } else { crate::stations::STATIONS[0].key });
}

/// The station playing now, by its place in the list.
pub fn on() -> Option<u8> {
    PLAYING.load(Ordering::Relaxed).then(|| AT.load(Ordering::Relaxed))
}

/// Plays a station by its key, and keeps it as the one Play starts.
pub fn play_station(data_dir: &Path, key: &str) {
    mute(false);
    AT.store(crate::stations::place(key), Ordering::Relaxed);
    let mut s = load(data_dir);
    if s.station != key {
        s.station = key.to_owned();
        let _ = save(data_dir, &s);
    }
    let run = RUN.fetch_add(1, Ordering::Relaxed) + 1;
    let logo = match crate::stations::by_key(key) {
        Some(b) => {
            s.url = b.url.into();
            s.name = b.name.into();
            decode_art(b.logo)
        }
        None => {
            // Your own station: no logo of ours for it.
            if s.name == DEFAULT_NAME {
                s.name = String::new();
            }
            if s.logo == DEFAULT_LOGO {
                s.logo = String::new();
            }
            None
        }
    };
    // Nothing of the station before stays up while this one tunes in.
    TITLE.lock().expect("radio").clear();
    *STATION.lock().expect("radio") = s.name.clone();
    *ART.lock().expect("radio art") = logo.map(std::sync::Arc::new);
    PLAYING.store(true, Ordering::Relaxed);
    TO_PANEL.store(s.output == "panel", Ordering::Relaxed);
    ERROR.lock().expect("radio").clear();
    std::thread::spawn(move || {
        while RUN.load(Ordering::Relaxed) == run {
            match stream(&s, run) {
                Ok(()) => break,
                Err(e) => {
                    tracing::warn!("radio: {e:#}");
                    *ERROR.lock().expect("radio") = format!("{e:#}");
                    std::thread::sleep(Duration::from_secs(3));
                }
            }
        }
        if RUN.load(Ordering::Relaxed) == run {
            PLAYING.store(false, Ordering::Relaxed);
        }
    });
}

/// StarScreen is about to start itself again (an update, new settings): the radio, if it's
/// playing, comes back on by itself.
pub fn leave_note(data_dir: &Path) {
    note_if(data_dir, PLAYING.load(Ordering::Relaxed));
}

fn note_if(data_dir: &Path, playing: bool) {
    if playing {
        let _ = std::fs::write(data_dir.join(NOTE), "");
    }
}

/// Just started: was the radio playing when StarScreen went to start itself again? Told once, and
/// only if that wasn't long ago (an update that never came back up isn't a wish for music tomorrow).
pub fn take_note(data_dir: &Path) -> bool {
    let f = data_dir.join(NOTE);
    let fresh = std::fs::metadata(&f).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().map_or(true, |d| d < Duration::from_secs(600)));
    let _ = std::fs::remove_file(&f);
    fresh
}
const NOTE: &str = "radio-was-on";

pub fn stop() {
    mute(false);
    RUN.fetch_add(1, Ordering::Relaxed);
    PLAYING.store(false, Ordering::Relaxed);
    TITLE.lock().expect("radio").clear();
    *ART.lock().expect("radio art") = None;
}

/// Up or down a step (15 of 100), kept for next time.
/// The People's Radio's request desk (the same one its Twitch !play uses).
const REQUEST_URL: &str = "https://thepeoplesradio.space/peoples_embed/StationOps/twitchrequest.php";

/// Sends a song request to The People's Radio under the player's name; returns what the station
/// answered, cleaned up to say aloud.
pub fn request(song: &str, user: &str) -> Result<String> {
    // Short enough to say.
    request_full(song, user).map(|(r, _)| if r.chars().count() > 200 { format!("{}…", r.chars().take(200).collect::<String>()) } else { r })
}

/// How a song request went, for the companion to tell in her own words.
#[derive(Clone, Debug)]
pub struct Outcome {
    /// The station took it.
    pub queued: bool,
    /// What was asked for (the pilot's words).
    pub asked: String,
    /// What went in: "The Prodigy - Voodoo People (Jetfire Remix)" when StarScreen picked from the
    /// station's list, else what was asked for.
    pub song: String,
    /// The station's own answer, cleaned up.
    pub reply: String,
}

pub fn request_outcome(song: &str, user: &str) -> Result<Outcome> {
    let (reply, used) = request_full(song, user)?;
    let queued = took_it(&reply);
    Ok(Outcome { queued, asked: clean_song(song), song: used, reply })
}

/// The station's answer, and the song that answer is about.
fn request_full(song: &str, user: &str) -> Result<(String, String)> {
    let used = clean_song(song);
    request_full_inner(song, user).map(|(r, u)| (r, u.unwrap_or(used)))
}

fn request_full_inner(song: &str, user: &str) -> Result<(String, Option<String>)> {
    request_looked_up(song, |s| request_once(s, user), search_once)
}

/// The station took the request.
fn took_it(reply: &str) -> bool {
    let r = reply.to_lowercase();
    !not_found(reply) && !r.contains("failed to submit") && (r.contains("submitted") || r.contains("queued") || r.contains("added to"))
}

/// A song in the station's library.
#[derive(Clone, Debug, PartialEq)]
struct Track {
    artist: String,
    title: String,
    /// Asked for lately: the station's own page won't offer it again yet.
    lately: bool,
}

/// Looks the song up in the station's library first (`find` asks for nothing), by sound as much as by
/// spelling, then asks the desk for exactly that one, once. The desk's own search only knows a name
/// as it's spelled: speech gives "andromedic" for Andromedik and "black lolita" for Blacklolita.
fn request_looked_up(song: &str, ask: impl Fn(&str) -> Result<String>, find: impl Fn(&str) -> Result<Vec<Track>>) -> Result<(String, Option<String>)> {
    let mut found = look_up(song, find);
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) as usize;
    for i in 0..found.len().min(3) {
        let t = found.swap_remove(at.wrapping_add(i) % found.len());
        let r = ask(&desk_words(&t))?;
        if took_it(&r) {
            return Ok(("Request submitted.".into(), Some(now_queued(&r).unwrap_or_else(|| format!("{} - {}", t.artist, t.title)))));
        }
    }
    request_with(song, ask)
}

/// "Artist Title" as the desk searches it, or its longest stretch without a quote mark (the desk's
/// page can trip over those).
fn desk_words(t: &Track) -> String {
    let all = format!("{} {}", t.artist, t.title);
    let best = all.split(['\'', '"', '\\', '%']).max_by_key(|p| p.trim().chars().count()).unwrap_or(&all);
    best.trim().chars().take(100).collect::<String>().trim().to_owned()
}

/// The song the desk says it queued: with several matches it lists them all, then takes one itself
/// ("Playing: Artist - Title Request submitted.").
fn now_queued(reply: &str) -> Option<String> {
    let rest = &reply[reply.rfind("Playing: ")? + 9..];
    let end = ["Request submitted", "Failed to submit"].iter().filter_map(|w| rest.find(w)).min().unwrap_or(rest.len());
    let t = rest[..end].trim();
    (!t.is_empty()).then(|| t.to_owned())
}

/// How a name sounds, near enough: "Andromedik" and "andromedic" are the same.
fn sound(text: &str) -> String {
    let c: Vec<char> = text.replace('&', " and ").to_lowercase().chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let next = c.get(i + 1).copied().unwrap_or(' ');
        let (s, n) = match c[i] {
            'p' if next == 'h' => ("f".to_owned(), 2),
            'c' if next == 'k' || next == 'h' => ("k".to_owned(), 2),
            'c' if "eiy".contains(next) => ("s".to_owned(), 1),
            'c' | 'q' => ("k".to_owned(), 1),
            'z' => ("s".to_owned(), 1),
            'x' => ("ks".to_owned(), 1),
            'y' => ("i".to_owned(), 1),
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => ("a".to_owned(), 1),
            'é' | 'è' | 'ê' | 'ë' => ("e".to_owned(), 1),
            'í' | 'ï' | 'î' => ("i".to_owned(), 1),
            'ó' | 'ö' | 'ô' | 'ø' | 'õ' => ("o".to_owned(), 1),
            'ú' | 'ü' | 'û' => ("u".to_owned(), 1),
            'ñ' => ("n".to_owned(), 1),
            ch if ch.is_alphanumeric() => (ch.to_string(), 1),
            _ => (String::new(), 1),
        };
        for ch in s.chars() {
            if ch.is_ascii_digit() || !out.ends_with(ch) {
                out.push(ch);
            }
        }
        i += n;
    }
    out
}

/// How alike two sounds are, 0 to 1.
fn alike(a: &str, b: &str) -> f32 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let most = a.len().max(b.len());
    if most == 0 {
        return 0.0;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diag = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let v = (diag + usize::from(x != y)).min(row[j] + 1).min(row[j + 1] + 1);
            diag = row[j + 1];
            row[j + 1] = v;
        }
    }
    1.0 - row[b.len()] as f32 / most as f32
}

/// How well `want` is heard somewhere in `text`: the best run of whole words, 0 when it isn't close.
fn heard_in(want: &str, text: &str) -> f32 {
    let key = sound(want);
    let n = want.split_whitespace().count();
    let w: Vec<&str> = text.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '&')).filter(|x| !x.is_empty()).collect();
    let mut best = 0f32;
    for from in 0..w.len() {
        for len in 1..=(n + 2).min(w.len() - from) {
            best = best.max(alike(&key, &sound(&w[from..from + len].join(" "))));
        }
    }
    // A short name has to be right.
    let least = if key.chars().count() < 6 { 0.99 } else { 0.8 };
    if best >= least { best } else { 0.0 }
}

/// How well a track answers what was asked for.
fn track_fits(want: &str, t: &Track) -> f32 {
    let one = |x: &str| {
        let bare = x.strip_prefix("the ").unwrap_or(x);
        let all = heard_in(bare, &t.artist).max(heard_in(bare, &t.title));
        // "around the world daft punk"
        all.max(heard_in(bare, &format!("{} {}", t.title, t.artist))).max(heard_in(bare, &format!("{} {}", t.artist, t.title)))
    };
    let both = want.rsplit_once(" by ").map_or(0.0, |(title, by)| {
        let (a, b) = (heard_in(title, &t.title), one(by));
        if a > 0.0 && b > 0.0 { (a + b) / 2.0 } else { 0.0 }
    });
    both.max(one(want))
}

/// What to type in the library's search box, which finds any part of an artist or a title: the words
/// as said, then the start of each longer word, also as it could be spelled.
fn search_words(want: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut add = |s: String| {
        if s.chars().count() >= 3 && !v.contains(&s) {
            v.push(s);
        }
    };
    let bare = |x: &str| x.strip_prefix("the ").unwrap_or(x).to_owned();
    match want.rsplit_once(" by ") {
        Some((title, by)) => {
            add(bare(title));
            add(want.to_owned());
            add(bare(by));
        }
        None => add(bare(want)),
    }
    let mut words: Vec<&str> = want.split_whitespace().filter(|w| w.chars().count() >= 4 && w.chars().all(char::is_alphanumeric)).collect();
    words.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
    for w in words.into_iter().take(2) {
        let n = w.chars().count();
        let stem: String = w.chars().take((n * 3 / 5).max(4)).collect();
        add(stem.clone());
        for (a, b) in [("c", "k"), ("k", "c"), ("ph", "f"), ("f", "ph")] {
            if stem.contains(a) {
                add(stem.replace(a, b));
            }
        }
        add(w.chars().take(4).collect());
    }
    v.truncate(7);
    v
}

/// The tracks in the station's library that answer a request best; none when nothing does or the
/// library can't be read.
fn look_up(song: &str, find: impl Fn(&str) -> Result<Vec<Track>>) -> Vec<Track> {
    let want = clean_song(song).to_lowercase();
    let mut best: Vec<Track> = Vec::new();
    let mut score = 0f32;
    for q in search_words(&want) {
        let got = match find(&q) {
            Ok(g) => g,
            Err(e) => {
                tracing::info!("radio library: {e:#}");
                break;
            }
        };
        for t in got.into_iter().filter(|t| is_song(&format!("{} - {}", t.artist, t.title))) {
            let f = track_fits(&want, &t);
            if f <= 0.0 || f < score - 0.005 || best.contains(&t) {
                continue;
            }
            if f > score + 0.005 {
                best.clear();
                score = f;
            }
            best.push(t);
        }
        if score > 0.99 {
            break;
        }
    }
    // A song of that very name before one that only has the words in it.
    let key = sound(want.rsplit_once(" by ").map_or(want.as_str(), |x| x.0));
    let named = |t: &Track| sound(t.title.split(['(', '[']).next().unwrap_or("")) == key;
    if best.iter().any(named) {
        best.retain(named);
    }
    if best.iter().any(|t| !t.lately) {
        best.retain(|t| !t.lately);
    }
    tracing::info!("radio library: {} for \"{want}\"{}", best.len(), best.first().map(|t| format!(", such as {} - {}", t.artist, t.title)).unwrap_or_default());
    best
}

const LIBRARY_URL: &str = "https://thepeoplesradio.space/peoples_embed/StationOps/requests.live.php";

/// The library search behind the station's own request page. It only looks: nothing is asked for.
fn search_once(words: &str) -> Result<Vec<Track>> {
    let (_, body) = station_page(LIBRARY_URL, &[("keyword", words)], 2_000_000)?;
    Ok(tracks_in(&body))
}

fn tracks_in(html: &str) -> Vec<Track> {
    let inside = |row: &str, class: &str| -> Option<String> {
        let mark = format!("class=\"{class}\">");
        let rest = &row[row.find(&mark)? + mark.len()..];
        let t = rest[..rest.find("</span>")?].replace("&amp;", "&").replace("&#39;", "'").replace("&#039;", "'").replace("&quot;", "\"");
        Some(t.trim().to_owned())
    };
    html.split("<li ")
        .skip(1)
        .filter_map(|row| Some(Track { title: inside(row, "jpl-title")?, artist: inside(row, "jpl-artist")?, lately: row.contains(">REQUESTED<") }))
        .filter(|t| !t.title.is_empty())
        .collect()
}

// ---- Songs from a panel: search the library, tap one ------------------------------------------------

/// Rows a panel shows.
const SONG_ROWS: usize = 6;

#[derive(Default)]
struct Songs {
    /// What was typed, and the answer to it.
    asked: String,
    find: String,
    list: Vec<Track>,
    note: String,
    seq: i32,
    said: i32,
    /// A request is on its way: one at a time.
    asking: bool,
}
static SONGS: Mutex<Option<Songs>> = Mutex::new(None);

fn songs<R>(f: impl FnOnce(&mut Songs) -> R) -> R {
    f(SONGS.lock().expect("songs").get_or_insert_with(Songs::default))
}

/// The songs with these words, for the panels. Waits for the typing to pause, so the station isn't
/// asked for every letter.
pub fn find_songs(typed: &str) {
    let q = typed.trim().to_owned();
    songs(|s| s.asked = typed.to_owned());
    let typed = typed.to_owned();
    if q.chars().count() < 2 {
        songs(|s| {
            s.find = typed;
            s.list.clear();
            s.note = if q.is_empty() { String::new() } else { "One more letter".into() };
            s.seq += 1;
        });
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(450));
        if songs(|s| s.asked != typed) {
            return;
        }
        let got = search_once(&q).map(|v| {
            let v = in_order(&q, v);
            // Nothing spelled like that: what sounds like it.
            if v.is_empty() && q.chars().count() >= 4 { look_up(&q, search_once) } else { v }
        });
        songs(|s| {
            if s.asked != typed {
                return;
            }
            (s.list, s.note) = match got {
                Ok(v) if v.is_empty() => (v, "Nothing in the library with that name".into()),
                Ok(v) if v.len() > SONG_ROWS => { let n = v.len(); (v, format!("The first {SONG_ROWS} of {n}. Type more to narrow it down.")) }
                Ok(v) => { let n = v.len(); (v, format!("{n} found. Tap one to request it.")) }
                Err(e) => {
                    tracing::info!("radio library: {e:#}");
                    (Vec::new(), "The station's library didn't answer. Try again in a moment.".into())
                }
            };
            s.list.truncate(SONG_ROWS);
            s.find = typed;
            s.seq += 1;
        });
    });
}

/// Songs only, those whose title or artist begins with what was typed first, and those that can't be
/// asked for again yet last.
fn in_order(q: &str, v: Vec<Track>) -> Vec<Track> {
    let q = q.to_lowercase();
    let mut out: Vec<Track> = Vec::new();
    for t in v.into_iter().filter(|t| is_song(&format!("{} - {}", t.artist, t.title))) {
        if !out.iter().any(|o| o.artist == t.artist && o.title == t.title) {
            out.push(t);
        }
    }
    out.sort_by_key(|t| (t.lately, !(t.title.to_lowercase().starts_with(&q) || t.artist.to_lowercase().starts_with(&q))));
    out
}

/// Requests the song in that row, if the list is still the one the panel showed.
pub fn ask_found(row: usize, seq: i32, user: String) {
    let Some(t) = songs(|s| {
        if s.seq != seq || s.asking {
            return None;
        }
        let t = s.list.get(row).filter(|t| !t.lately).cloned()?;
        s.asking = true;
        s.note = "Asking the station...".into();
        Some(t)
    }) else {
        return;
    };
    std::thread::spawn(move || {
        let (ok, note) = ask_for(&t.artist, &t.title, &user);
        songs(|s| {
            s.asking = false;
            s.note = note;
            s.said += 1;
            if ok {
                // The station won't take it again for a while.
                if let Some(x) = s.list.iter_mut().find(|x| **x == t) {
                    x.lately = true;
                }
                s.seq += 1;
            }
        });
    });
}

/// Asks the station for this song: whether it took it, and what to show.
pub fn ask_for(artist: &str, title: &str, user: &str) -> (bool, String) {
    let t = Track { artist: artist.to_owned(), title: title.to_owned(), lately: false };
    let name = format!("{artist} - {title}");
    tracing::info!("radio: requesting \"{name}\" from a panel for {user}");
    let (ok, note) = match &request_once(&desk_words(&t), user) {
        Ok(r) if took_it(r) => (true, format!("Requested: {}", now_queued(r).unwrap_or(name))),
        Ok(r) => (false, format!("Not taken: {r}")),
        Err(e) => (false, format!("Not sent: {e:#}")),
    };
    tracing::info!("radio request: {note}");
    (ok, note)
}

pub fn publish_songs(snap: &mut crate::snapshot::Snapshot) {
    use crate::fields_gen::id;
    use crate::wire::Value;
    let txt = |s: &str| Value::Str(crate::wire::truncate_utf8(s, 63).to_owned());
    songs(|s| {
        snap.put(id::SONG_FIND, txt(&s.find));
        for i in 0..SONG_ROWS {
            snap.put(id::SONG_0 + i as u16, s.list.get(i).map_or(Value::Absent, song_row));
        }
        snap.put(id::SONG_NOTE, txt(&s.note));
        snap.put(id::SONG_SEQ, Value::I32(s.seq));
        snap.put(id::SONG_SAID, Value::I32(s.said));
    });
}

fn song_row(t: &Track) -> crate::wire::Value {
    let one = |s: &str, n: usize| crate::wire::truncate_utf8(&s.replace('|', "/"), n).trim_end().to_owned();
    let title = one(&t.title, 36);
    // The artist gets what the title leaves of the 63 there are.
    let artist = one(&t.artist, 63 - 3 - title.len());
    crate::wire::Value::Str(format!("{title}|{artist}|{}", u8::from(t.lately)))
}

/// Asks the desk (`ask`) for a song in every way it might know it, until it takes one.
fn request_with(song: &str, ask: impl Fn(&str) -> Result<String>) -> Result<(String, Option<String>)> {
    let whole = clean_song(song);
    for (i, t) in ways_to_ask(song).into_iter().enumerate() {
        let r = ask(&t)?;
        let used = (i > 0).then(|| t.clone());
        // Just an artist: the station lists some of their songs. Ask for one of those, and only a
        // song (not a fun fact, a station ID or an advert); theirs, when an artist was named too.
        // The desk may have taken one of them already: asking again would queue a second song.
        if let Some(song) = now_queued(&r) {
            if took_it(&r) {
                return Ok(("Request submitted.".into(), Some(song)));
            }
        }
        let mut choices = song_choices(&r);
        if !choices.is_empty() {
            if let Some((_, by)) = whole.rsplit_once(" by ") {
                let by = by.trim_start_matches("the ").to_lowercase();
                if choices.iter().any(|c| c.to_lowercase().contains(&by)) {
                    choices.retain(|c| c.to_lowercase().contains(&by));
                }
            }
            let pick = &choices[(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) as usize) % choices.len()];
            // The station searches song titles: ask for the title, then the whole "Artist - Title".
            if let Some((_, title)) = pick.split_once(" - ") {
                let r = ask(title.trim())?;
                if !not_found(&r) && song_choices(&r).is_empty() && !r.to_lowercase().starts_with("ambiguous") {
                    return Ok((r, Some(pick.clone())));
                }
            }
            return ask(pick).map(|r| (r, Some(pick.clone())));
        }
        if r.to_lowercase().starts_with("ambiguous") {
            return Ok((format!("The People's Radio found nothing but station extras for {whole}; try a song title."), None));
        }
        if !not_found(&r) {
            return Ok((r, used));
        }
    }
    Ok((format!("The People's Radio couldn't find {whole}."), None))
}

/// The song or artist alone, out of the way it was asked for: "to hear the cantina band" and
/// "a song by the cantina band" are both "the cantina band".
pub fn clean_song(song: &str) -> String {
    const LEADS: [&str; 49] = [
        "i'd like to ", "i would like to ", "i want to ", "i wanna ", "i'd love to ", "can you ", "could you ", "can we ", "can i ", "please ", "let's ", "to ", "hear ", "listen to ", "request ", "play me ", "play us ", "play ", "put on ", "queue up ",
        "queue ", "get me ", "how about ", "i'd like ", "i want ", "a song request for ", "a request for ", "for ", "the song called ", "a song called ", "the song ", "the track ", "song called ", "a song by ", "a track by ", "a tune by ", "some songs by ", "songs by ",
        "song by ", "music by ", "something by ", "anything by ", "something from ", "anything from ", "a track from ", "a song from ", "music from ", "songs from ", "some ",
    ];
    const TAILS: [&str; 14] = [
        " please", " for me", " for us", " next", " now", " thanks", " on the people's radio", " from the people's radio", " to the people's radio", " on tpr", " on the radio", " from the radio", " on the station", " again",
    ];
    let mut s = song.split_whitespace().collect::<Vec<_>>().join(" ");
    s = s.trim_matches(['"', '.', '!', '?', ',']).to_owned();
    loop {
        let low = s.to_lowercase();
        // Lower case can change a word's length in some languages: then it's left as it is.
        let cut = if low.len() != s.len() {
            None
        } else if let Some(l) = LEADS.iter().find(|l| low.starts_with(**l) && low.len() > l.len() + 1) {
            Some(s[l.len()..].trim().to_owned())
        } else {
            TAILS.iter().find(|t| low.ends_with(**t) && low.len() > t.len() + 1).map(|t| s[..s.len() - t.len()].trim().to_owned())
        };
        match cut {
            Some(c) => s = c,
            None => return s,
        }
    }
}

/// What to ask the station for, the likeliest first, at most eight.
fn ways_to_ask(song: &str) -> Vec<String> {
    fn add(v: &mut Vec<String>, s: &str) {
        let s = s.trim();
        if s.chars().count() >= 2 && !v.iter().any(|x| x.eq_ignore_ascii_case(s)) {
            v.push(s.to_owned());
        }
        // "The Prodigy": the station's search may only know "Prodigy".
        if s.get(..4).is_some_and(|t| t.eq_ignore_ascii_case("the ")) && s.len() > 5 {
            let r = s[4..].trim();
            if !v.iter().any(|x| x.eq_ignore_ascii_case(r)) {
                v.push(r.to_owned());
            }
        }
    }
    let whole = clean_song(song);
    let mut v = Vec::new();
    add(&mut v, &whole);
    // "Voodoo People by The Prodigy": the title, then the artist.
    if let Some((title, by)) = whole.rsplit_once(" by ") {
        add(&mut v, title);
        add(&mut v, by);
    }
    // Speech often runs a name together ("subfocus" for Sub Focus): try it as two words.
    v.extend(split_tries(&whole));
    // Or takes one apart ("hot caller" for Hotcaller).
    for t in join_tries(&whole) {
        add(&mut v, &t);
    }
    // And just as it was said, in case a word taken off belongs to the title.
    let said = song.trim();
    if !v.iter().any(|x| x.eq_ignore_ascii_case(said)) {
        v.truncate(7);
        v.push(said.to_owned());
    }
    v.truncate(8);
    v
}

/// The songs in the station's "Ambiguous input. Did you mean one of the following? A -OR- B -OR- C"
/// answer, leaving out what isn't music.
fn song_choices(reply: &str) -> Vec<String> {
    let Some(i) = reply.find("Did you mean") else { return Vec::new() };
    let rest = &reply[i..];
    let Some(q) = rest.find('?') else { return Vec::new() };
    rest[q + 1..]
        .split("-OR-")
        .map(|c| c.trim().trim_end_matches(['.', '?']).trim().to_owned())
        .filter(|c| !c.is_empty() && is_song(c))
        .collect()
}

/// Not a song: the station's own spots.
pub fn is_song(title: &str) -> bool {
    let t = title.to_lowercase();
    !["fun fact", "station id", "commercial", "advert", "promo", "news", "scnn", "jingle", "sweeper", "deep dive", "hottest mix", "interview", "shout out", "shoutout"]
        .iter()
        .any(|w| t.contains(w))
}

fn not_found(reply: &str) -> bool {
    let r = reply.to_lowercase();
    r.contains("not found") || r.contains("no match") || r.contains("couldn't find")
}

/// Two to four words with a pair of them run together, and "and" as "&": the station finds a title
/// only as it's spelled.
fn join_tries(song: &str) -> Vec<String> {
    let w: Vec<&str> = song.split_whitespace().collect();
    let mut out = Vec::new();
    if (2..=4).contains(&w.len()) {
        const SMALL: [&str; 14] = ["the", "a", "an", "and", "of", "in", "on", "to", "by", "my", "your", "is", "for", "with"];
        for i in 0..w.len() - 1 {
            // (Nobody writes "theband".)
            if [w[i], w[i + 1]].iter().any(|x| SMALL.contains(&x.to_lowercase().as_str()) || !x.chars().all(char::is_alphanumeric)) {
                continue;
            }
            let mut t: Vec<String> = w[..i].iter().map(|x| (*x).to_owned()).collect();
            t.push(format!("{}{}", w[i], w[i + 1]));
            t.extend(w[i + 2..].iter().map(|x| (*x).to_owned()));
            out.push(t.join(" "));
        }
    }
    if w.iter().any(|x| x.eq_ignore_ascii_case("and")) {
        out.push(w.iter().map(|x| if x.eq_ignore_ascii_case("and") { "&" } else { x }).collect::<Vec<_>>().join(" "));
    }
    out
}

/// A single long word split in two, the likeliest first ("subfocus" → "sub focus", …); at most three.
fn split_tries(song: &str) -> Vec<String> {
    let w = song.trim();
    if w.contains(char::is_whitespace) || w.chars().count() < 7 || !w.chars().all(char::is_alphanumeric) {
        return Vec::new();
    }
    let c: Vec<char> = w.chars().collect();
    let vowel = |ch: char| "aeiouy".contains(ch.to_ascii_lowercase());
    // Splits between a vowel and a consonant read most like two words.
    let mut at: Vec<usize> = (3..=c.len() - 3).collect();
    at.sort_by_key(|&i| (u8::from(!(vowel(c[i - 1]) != vowel(c[i]))), (i as i64 - c.len() as i64 / 2).abs()));
    at.into_iter().take(3).map(|i| format!("{} {}", c[..i].iter().collect::<String>(), c[i..].iter().collect::<String>())).collect()
}

fn request_once(song: &str, user: &str) -> Result<String> {
    let r = request_once_inner(song, user);
    match &r {
        Ok(a) => tracing::info!("radio request: asked for \"{song}\", the station said: {}", a.chars().take(300).collect::<String>()),
        Err(e) => tracing::info!("radio request: asked for \"{song}\": {e:#}"),
    }
    r
}

/// Your name as the station gets it.
pub fn user_name(user: &str) -> String {
    let user: String = user.chars().filter(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ' ')).take(40).collect();
    if user.trim().is_empty() { "StarScreen listener".to_owned() } else { user.trim().to_owned() }
}

fn request_once_inner(song: &str, user: &str) -> Result<String> {
    let song: String = song.chars().filter(|c| !c.is_control()).take(120).collect();
    let song = song.trim();
    if song.is_empty() {
        anyhow::bail!("say what to play");
    }
    let user = user_name(user);
    let (code, body) = station_page(REQUEST_URL, &[("input", song), ("username", &user)], 400_000)?;
    let why = clean_reply(&body);
    if code == 200 {
        return Ok(why);
    }
    if why == "Request sent to The People's Radio." {
        anyhow::bail!("{}", refusal(code))
    }
    anyhow::bail!("{why}")
}

/// A page of the station's website: its status and what it says.
fn station_page(url: &str, ask: &[(&str, &str)], most: u64) -> Result<(u16, String)> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout_read(std::time::Duration::from_secs(20))
        .user_agent(concat!("StarScreen/", env!("CARGO_PKG_VERSION")))
        .build();
    // The station's web host checks for a browser first: it answers with a script that sets a
    // "humans_…" cookie and reloads. StarScreen sets that cookie and asks again, as a browser
    // would, and keeps it for the next request.
    for attempt in 0..2 {
        let mut req = agent.get(url);
        for (k, v) in ask {
            req = req.query(k, v);
        }
        if let Some(c) = HOST_COOKIE.lock().expect("radio cookie").clone() {
            req = req.set("Cookie", &c);
        }
        let (code, r) = match req.call() {
            Ok(r) => (200, r),
            Err(ureq::Error::Status(code, r)) => (code, r),
            Err(e) => anyhow::bail!("couldn't reach the station ({})", e.kind()),
        };
        let mut raw = Vec::new();
        let read = r.into_reader().take(most).read_to_end(&mut raw);
        if code == 200 {
            read?;
        }
        let body = String::from_utf8_lossy(&raw).into_owned();
        let Some(c) = host_check_cookie(&body) else { return Ok((code, body)) };
        *HOST_COOKIE.lock().expect("radio cookie") = Some(c);
        if attempt == 1 {
            anyhow::bail!("the station's website is checking for a browser and didn't let StarScreen through");
        }
    }
    anyhow::bail!("the station didn't answer")
}

/// Sends a form to a page of the station's website, once: its status and what it says. The page is
/// looked at first, which gets past the web host's browser check, so the form itself isn't what's
/// turned away.
pub fn station_form(url: &str, form: &[(&str, &str)]) -> Result<(u16, String)> {
    station_page(url, &[], 20_000)?;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout_read(std::time::Duration::from_secs(15))
        .redirects(0)
        .user_agent(concat!("StarScreen/", env!("CARGO_PKG_VERSION")))
        .build();
    let mut req = agent.post(url);
    if let Some(c) = HOST_COOKIE.lock().expect("radio cookie").clone() {
        req = req.set("Cookie", &c);
    }
    let (code, r) = match req.send_form(form) {
        Ok(r) => (r.status(), r),
        Err(ureq::Error::Status(code, r)) => (code, r),
        Err(e) => anyhow::bail!("couldn't reach the station ({})", e.kind()),
    };
    let mut raw = Vec::new();
    r.into_reader().take(4000).read_to_end(&mut raw)?;
    Ok((code, String::from_utf8_lossy(&raw).into_owned()))
}

static HOST_COOKIE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The cookie a web host's browser check sets: `document.cookie = "humans_21909=1"` gives
/// "humans_21909=1".
fn host_check_cookie(body: &str) -> Option<String> {
    let i = body.find("document.cookie")?;
    let rest = &body[i..];
    let q = rest.find('"')? + 1;
    let end = rest[q..].find('"')? + q;
    let c = rest[q..end].split(';').next()?.trim();
    let (k, v) = c.split_once('=')?;
    (!k.is_empty() && k.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') && v.chars().all(|ch| ch.is_ascii_alphanumeric())).then(|| c.to_owned())
}

/// What a refusal with no message of its own means.
fn refusal(code: u16) -> &'static str {
    match code {
        409 => "it's already asked for, or asked for too recently",
        404 => "it couldn't find that song",
        429 => "too many requests just now; try again in a minute",
        _ => "the station said no",
    }
}

/// The station's answer without markup, one line, short enough to say.
fn clean_reply(body: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in body.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\"");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if out.is_empty() || out.contains("Error Connecting To WebProxy Service") {
        "Request sent to The People's Radio.".into()
    } else {
        out // (Long lists end with the song the desk took: none of it is cut.)
    }
}

/// The next waveform style (tapped on a panel), round and round.
pub fn next_wave(data_dir: &Path) -> String {
    let mut s = load(data_dir);
    s.wave = WAVES[(usize::from(wave_at(&s.wave)) + 1) % WAVES.len()].into();
    let _ = save(data_dir, &s);
    s.wave
}

pub fn nudge(data_dir: &Path, up: bool) -> u8 {
    let mut s = load(data_dir);
    s.volume = if up { (s.volume + 15).min(100) } else { s.volume.saturating_sub(15).max(5) };
    VOLUME.store(s.volume, Ordering::Relaxed);
    mute(false);
    let _ = save(data_dir, &s);
    s.volume
}

/// Silent, with the station still running, so it comes back where it is. The volume buttons, a new
/// station and stopping it end it too.
pub static MUTED: AtomicBool = AtomicBool::new(false);

pub fn mute(on: bool) {
    if MUTED.swap(on, Ordering::Relaxed) != on {
        tracing::info!("radio: {}", if on { "muted" } else { "not muted" });
    }
}

/// The line beside "on the air" on the panels: the channel, and that it's muted.
pub fn channel_line(freq: Option<&str>) -> Option<String> {
    let ch = freq.map(|f| format!("Channel {f}"));
    if !MUTED.load(Ordering::Relaxed) {
        return ch;
    }
    Some(ch.map_or("Muted".to_owned(), |c| format!("Muted. {c}")))
}

/// Whether a panel that can play it is connected.
pub fn panel_ready() -> bool {
    crate::panels::PANELS.lock().expect("panels").values().any(|p| has_speaker(&p.board))
}

/// Moves the radio to a panel's speaker, or back to this PC. What's playing goes on where it was.
pub fn set_output(data_dir: &Path, panel: bool) {
    let mut s = load(data_dir);
    s.output = if panel { "panel".into() } else { "windows".into() };
    if let Err(e) = save(data_dir, &s) {
        tracing::warn!("radio.json: {e:#}");
    }
    TO_PANEL.store(panel, Ordering::Relaxed);
    tracing::info!("radio: plays through {}", if panel { "a panel's speaker" } else { "this PC" });
}

/// "Switch the radio to the panel", "put the music on Windows", "change the radio output" (folded):
/// where to (none: the other one), and whether to start it too ("play the radio on the panel").
pub fn output_ask(t: &str) -> Option<(Option<bool>, bool)> {
    let w: Vec<&str> = t.split(' ').collect();
    let (verb, rest) = w.split_first()?;
    let play = matches!(*verb, "play" | "start");
    // ("Radio to the panel" has no verb.)
    let rest = if *verb == "radio" || *verb == "music" { &w[..] } else { rest };
    if !(play || matches!(*verb, "radio" | "music" | "switch" | "move" | "put" | "send" | "change" | "route" | "swap" | "set" | "transfer" | "toggle")) {
        return None;
    }
    let rest: Vec<&str> = rest.iter().copied().filter(|x| !matches!(*x, "the" | "my" | "a" | "back" | "over" | "some" | "this" | "your")).collect();
    let (subject, rest) = rest.split_first()?;
    if !matches!(*subject, "radio" | "music" | "radio's") {
        return None;
    }
    let mut rest = rest;
    let named = matches!(rest.first(), Some(&("output" | "sound" | "audio" | "speaker" | "speakers")));
    if named {
        rest = &rest[1..];
    }
    if rest.is_empty() {
        return (named && !play).then_some((None, false));
    }
    if !matches!(rest[0], "to" | "on" | "through" | "from" | "onto" | "out") {
        return None;
    }
    let panel = place(&rest[1..])?;
    Some((Some(panel), play))
}

fn gain() -> f32 {
    if MUTED.load(Ordering::Relaxed) {
        return 0.0;
    }
    let v = VOLUME.load(Ordering::Relaxed).min(100) as f32 / 100.0;
    let v = v * v; // loudness follows the square, so the steps sound even
    // (Only when both come from the same place: on speakers of its own the radio isn't in her way.)
    if DUCK.load(Ordering::Relaxed) && (VOICES.load(Ordering::Relaxed) > 0) == TO_PANEL.load(Ordering::Relaxed) { v * 0.2 } else { v }
}

/// Strips Shoutcast's in-band metadata (every `metaint` bytes) from the stream, noting the title.
pub struct Icy {
    metaint: usize,
    left: usize,
    meta_left: usize,
    meta: Vec<u8>,
}

impl Icy {
    pub fn new(metaint: usize) -> Icy {
        Icy { metaint, left: metaint, meta_left: 0, meta: Vec::new() }
    }

    /// Audio bytes out of `buf`; titles go to `title`.
    pub fn feed(&mut self, mut buf: &[u8], audio: &mut Vec<u8>, title: &mut Option<String>) {
        if self.metaint == 0 {
            audio.extend_from_slice(buf);
            return;
        }
        while !buf.is_empty() {
            if self.meta_left > 0 {
                let n = self.meta_left.min(buf.len());
                self.meta.extend_from_slice(&buf[..n]);
                self.meta_left -= n;
                buf = &buf[n..];
                if self.meta_left == 0 {
                    let text = String::from_utf8_lossy(&self.meta).into_owned();
                    if let Some(t) = text.split("StreamTitle='").nth(1).and_then(|r| r.split("';").next()) {
                        *title = Some(t.trim().to_owned());
                    }
                    self.meta.clear();
                    self.left = self.metaint;
                }
            } else if self.left == 0 {
                self.meta_left = buf[0] as usize * 16;
                buf = &buf[1..];
                if self.meta_left == 0 {
                    self.left = self.metaint;
                }
            } else {
                let n = self.left.min(buf.len());
                audio.extend_from_slice(&buf[..n]);
                self.left -= n;
                buf = &buf[n..];
            }
        }
    }
}

/// G.711 μ-law, the panel stream's 8-bit samples.
pub fn mulaw(s: i16) -> u8 {
    const BIAS: i32 = 0x84;
    let mut v = s as i32;
    let sign = if v < 0 { 0x80 } else { 0 };
    if v < 0 {
        v = -v;
    }
    v = (v + BIAS).min(32635 + BIAS);
    let mut exp = 7;
    let mut mask = 0x4000;
    while exp > 0 && v & mask == 0 {
        exp -= 1;
        mask >>= 1;
    }
    let mant = (v >> (exp + 3)) & 0x0F;
    !(sign | (exp << 4) | mant) as u8
}

/// Mono at 16 kHz from interleaved PCM at any rate (linear interpolation; a little smoothing first).
pub struct Down {
    pos: f64,
    prev: f32,
    lp: f32,
}

impl Down {
    pub fn new() -> Down {
        Down { pos: 0.0, prev: 0.0, lp: 0.0 }
    }
    pub fn run(&mut self, pcm: &[i16], channels: usize, rate: u32, out: &mut Vec<i16>) {
        let step = rate as f64 / PANEL_RATE as f64;
        let frames = pcm.len() / channels.max(1);
        let a = (PANEL_RATE as f32 / rate as f32).min(1.0) * 0.9;
        let mut mono: Vec<f32> = Vec::with_capacity(frames);
        for f in 0..frames {
            let mut v = 0.0;
            for c in 0..channels {
                v += pcm[f * channels + c] as f32;
            }
            self.lp += a * (v / channels as f32 - self.lp);
            mono.push(self.lp);
        }
        while self.pos < frames as f64 {
            let i = self.pos.floor() as usize;
            let f = (self.pos - i as f64) as f32;
            let a = if i == 0 { self.prev } else { mono[i - 1] };
            let b = mono[i];
            out.push((a + (b - a) * f) as i16);
            self.pos += step;
        }
        self.pos -= frames as f64;
        if let Some(l) = mono.last() {
            self.prev = *l;
        }
    }
}

/// Music for a panel's thumb-sized speaker: the deep bass it can't play is taken out (it would only use up the
/// room there is), quiet passages are brought up, and the peaks are held just under the top. The volume comes after.
pub struct Loud {
    b: [f32; 5],
    z: [f32; 2],
    power: f32,
    gain: f32,
    ahead: std::collections::VecDeque<f32>,
    holds: std::collections::VecDeque<f32>,
}

impl Loud {
    /// What the limiter sees coming: 2 ms.
    const AHEAD: usize = 32;
    const TOP: f32 = 24000.0;
    const LEVEL: f32 = 11000.0;

    pub fn new() -> Loud {
        // Second-order Butterworth, nothing much below 180 Hz.
        let w = 2.0 * std::f32::consts::PI * 180.0 / PANEL_RATE as f32;
        let (c, al) = (w.cos(), w.sin() / std::f32::consts::SQRT_2);
        let a0 = 1.0 + al;
        Loud {
            b: [(1.0 + c) / 2.0 / a0, -(1.0 + c) / a0, (1.0 + c) / 2.0 / a0, -2.0 * c / a0, (1.0 - al) / a0],
            z: [0.0; 2],
            power: 0.0,
            gain: 1.0,
            ahead: std::iter::repeat_n(0.0, Self::AHEAD).collect(),
            holds: std::iter::repeat_n(1.0, 2 * Self::AHEAD).collect(),
        }
    }

    pub fn run(&mut self, pcm: &mut [i16]) {
        let rate = PANEL_RATE as f32;
        for s in pcm.iter_mut() {
            let x = *s as f32;
            let y = self.b[0] * x + self.z[0];
            self.z[0] = self.b[1] * x - self.b[3] * y + self.z[1];
            self.z[1] = self.b[2] * x - self.b[4] * y;
            // The level over the last 100 ms or so; near silence keeps the gain it had (no hiss coming up).
            self.power += (y * y - self.power) / (0.1 * rate);
            let rms = self.power.max(0.0).sqrt();
            if rms > 200.0 {
                let want = (Self::LEVEL / rms).clamp(0.5, 5.0);
                let secs = if want < self.gain { 0.03 } else { 0.6 };
                self.gain += (want - self.gain) / (secs * rate);
            }
            let y = y * self.gain;
            // The limiter: the lowest gain any sample in sight needs, eased into over the 2 ms.
            self.ahead.push_back(y);
            self.holds.push_back((Self::TOP / y.abs().max(1.0)).min(1.0));
            self.holds.pop_front();
            let n = Self::AHEAD;
            let hold: f32 = (0..n).map(|k| self.holds.range(k + 1..=k + n).fold(1.0f32, |a, v| a.min(*v))).sum::<f32>() / n as f32;
            let out = self.ahead.pop_front().unwrap_or(0.0) * hold;
            *s = out.clamp(-32767.0, 32767.0) as i16;
        }
    }
}

/// The stream's decoder: MP3, or AAC in ADTS frames (plain AAC and AAC+, which HCN sends).
enum Kind {
    Mp3(Box<nanomp3_core::Decoder>, Vec<i16>),
    Aac(Box<rusty_aac::AacDecoder>),
}

struct Dec {
    kind: Kind,
    channels: usize,
    rate: u32,
}

impl Dec {
    fn new(aac: bool) -> Dec {
        let kind = if aac { Kind::Aac(Box::new(rusty_aac::AacDecoder::new())) } else { Kind::Mp3(Box::new(nanomp3_core::Decoder::new()), vec![0i16; nanomp3_core::MAX_SAMPLES_PER_FRAME]) };
        Dec { kind, channels: 2, rate: 44100 }
    }

    /// The next frame of `b` into `pcm` (interleaved; empty when those bytes held no sound): the
    /// bytes used, or none until more of the stream is in.
    fn next(&mut self, b: &[u8], pcm: &mut Vec<i16>) -> Option<usize> {
        pcm.clear();
        match &mut self.kind {
            Kind::Mp3(d, buf) => {
                // Enough for the decoder to see whole frames.
                if b.len() <= 8192 {
                    return None;
                }
                let (used, r) = d.decode(b, buf);
                if let Ok(i) = r {
                    self.channels = i.channels.num() as usize;
                    self.rate = i.sample_rate;
                    pcm.extend_from_slice(&buf[..i.samples_produced * self.channels]);
                }
                Some(used.max(1))
            }
            Kind::Aac(d) => {
                // A stream starts anywhere in a frame: a frame is one that the next one follows.
                if b.len() < 9 {
                    return None;
                }
                let Some(len) = rusty_aac::parse_adts(b).ok().map(|h| h.frame_length).filter(|&l| l > 7) else {
                    return Some(1 + b[1..].iter().position(|&x| x == 0xFF).unwrap_or(b.len() - 1));
                };
                if b.len() < len + 2 {
                    return None;
                }
                if b[len] != 0xFF || b[len + 1] & 0xF6 != 0xF0 {
                    return Some(1);
                }
                match d.decode(&b[..len], None) {
                    Ok(f) if f.channels > 0 => {
                        self.channels = f.channels as usize;
                        self.rate = f.sample_rate as u32;
                        pcm.extend(f.samples.iter().map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16));
                    }
                    Ok(_) => {}
                    Err(e) => tracing::debug!("radio: an AAC frame didn't decode ({e:?})"),
                }
                Some(len)
            }
        }
    }
}

fn stream(s: &Settings, run: u64) -> Result<()> {
    let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(20)).build();
    let resp = agent.get(&s.url).set("Icy-MetaData", "1").set("User-Agent", "StarScreen (github.com/jade-on-mesh/StarScreen)").call()?;
    let metaint: usize = resp.header("icy-metaint").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    if let Some(ct) = resp.header("content-type") {
        if !ct.contains("mpeg") && !ct.contains("mp3") && !ct.contains("aac") {
            bail!("the station sends {ct}, and StarScreen plays MP3 and AAC streams");
        }
    }
    let aac = resp.header("content-type").is_some_and(|ct| ct.contains("aac"));
    tracing::info!("radio: playing {}", s.url);
    // A station of your own goes by the name it gives itself.
    if crate::stations::by_key(&s.station).is_none() {
        *STATION.lock().expect("radio") = resp.header("icy-name").map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| s.name.clone());
        if !s.logo.is_empty() && ART.lock().expect("radio art").is_none() {
            art_for(String::new(), s, run);
        }
    }
    LEVELS.lock().expect("radio levels").clear();
    let (mut bars, mut acc) = (0u64, Acc::default());
    ERROR.lock().expect("radio").clear();
    let mut body = resp.into_reader();
    let mut icy = Icy::new(metaint);
    let mut dec = Dec::new(aac);
    let mut pcm: Vec<i16> = Vec::new();
    let mut mp3: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 16384];
    let mut out: Option<crate::voiceaudio::Stream> = None;
    let mut down = Down::new();
    let (mut loud, mut fresh) = (Loud::new(), Vec::new());
    let mut mono: Vec<i16> = Vec::new();
    let (mut t0, mut sent, mut on_panel) = (Instant::now(), 0u64, false);
    while RUN.load(Ordering::Relaxed) == run {
        let n = body.read(&mut buf)?;
        if n == 0 {
            bail!("the station stopped sending");
        }
        // Stopped, or another station picked, while this waited.
        if RUN.load(Ordering::Relaxed) != run {
            break;
        }
        let mut title = None;
        icy.feed(&buf[..n], &mut mp3, &mut title);
        if let Some(t) = title {
            let t = crate::stations::tidy_title(&s.station, &t);
            if !t.is_empty() {
                tracing::info!("radio: {t}");
            }
            if *TITLE.lock().expect("radio") != t {
                *TITLE.lock().expect("radio") = t.clone();
                // The last song's cover goes with it: the logo until this one's is found.
                if let Some(b) = crate::stations::by_key(&s.station) {
                    *ART.lock().expect("radio art") = decode_art(b.logo).map(std::sync::Arc::new);
                }
                crate::played::heard(&s.station, &t, true);
                art_for(t, s, run);
            }
        }
        // Decode while there's enough for the decoder to see whole frames.
        let mut at = 0;
        while let Some(used) = dec.next(&mp3[at..], &mut pcm) {
            at += used;
            if pcm.is_empty() {
                continue;
            }
            let (ch, rate) = (dec.channels, dec.rate);
            let samples = &mut pcm[..];
            let g = gain();
            // The waveform shows the music, whatever the volume: levels from before the gain.
            let shown: Vec<i16> = samples.to_vec();
            for v in samples.iter_mut() {
                *v = (*v as f32 * g) as i16;
            }
            let to_panel = TO_PANEL.load(Ordering::Relaxed);
            if to_panel != on_panel {
                // Moved while it plays: the panel's clock starts now, with nothing left over from before.
                on_panel = to_panel;
                (t0, sent) = (Instant::now(), 0);
                mono.clear();
                (down, loud) = (Down::new(), Loud::new());
            }
            if to_panel {
                out = None;
                // Heard on the panel once its quarter-second buffer and what's on the way have played.
                let ahead = Duration::from_micros(sent * 1_000_000 / PANEL_RATE as u64).saturating_sub(t0.elapsed());
                note_levels(&shown, ch, rate, ahead + Duration::from_millis(450), &mut bars, &mut acc);
                fresh.clear();
                down.run(&shown, ch, rate, &mut fresh);
                loud.run(&mut fresh);
                mono.extend(fresh.iter().map(|v| (*v as f32 * g) as i16));
                while mono.len() >= PANEL_FRAME {
                    let mut frame: Vec<i16> = mono.drain(..PANEL_FRAME).collect();
                    *FED.lock().expect("fed") = Some(Instant::now());
                    mix_voice(&mut frame);
                    push_frame(frame.into_iter().map(mulaw).collect());
                    // Real time, a third of a second ahead of the panel at most.
                    sent += PANEL_FRAME as u64;
                    let ahead = Duration::from_micros(sent * 1_000_000 / PANEL_RATE as u64).saturating_sub(t0.elapsed());
                    if ahead > Duration::from_millis(350) {
                        std::thread::sleep(ahead - Duration::from_millis(350));
                    }
                }
            } else {
                if out.as_ref().is_none_or(|o| o.rate != rate || o.channels != ch as u16) {
                    out = Some(crate::voiceaudio::Stream::open(rate, ch as u16)?);
                }
                if let Some(o) = &mut out {
                    note_levels(&shown, ch, rate, o.queued() + Duration::from_millis(samples.len() as u64 * 1000 / (rate as u64 * ch as u64)), &mut bars, &mut acc);
                    o.write(samples)?;
                }
            }
        }
        mp3.drain(..at);
    }
    Ok(())
}

fn push_frame(frame: Vec<u8>) {
    let mut q = PANEL_AUDIO.lock().expect("radio");
    q.1.push_back(frame);
    while q.1.len() > 48 {
        q.1.pop_front();
        q.0 += 1;
    }
}

// ---- The companion's voice on a panel's speaker ------------------------------------------------------
// The panel plays one stream. With the radio on it too, her voice is mixed into the radio's own
// messages (the radio dips); with the radio off or on this PC, it is the stream.

struct Voice {
    id: u64,
    pcm: Vec<i16>,
    pos: usize,
}
static VOICE: Mutex<Option<Voice>> = Mutex::new(None);
/// Lines of hers on their way to a panel.
static VOICES: AtomicU64 = AtomicU64::new(0);
/// When the radio last sent a panel anything.
static FED: Mutex<Option<Instant>> = Mutex::new(None);
/// How far ahead of the panel her voice alone is sent: a little over what it holds before it plays.
const VOICE_LEAD: Duration = Duration::from_millis(440);
/// What the panel holds before it plays (RADIO_START in vmfd_audio.c), and a little silence to end on.
const VOICE_LEAST: usize = 7200;
const VOICE_TAIL: usize = 3200;

fn radio_feeds() -> bool {
    PLAYING.load(Ordering::Relaxed) && TO_PANEL.load(Ordering::Relaxed) && FED.lock().expect("fed").is_some_and(|t| t.elapsed() < Duration::from_millis(500))
}

/// The next of her voice on top of what's in the frame.
fn mix_voice(frame: &mut [i16]) {
    if let Some(v) = VOICE.lock().expect("voice").as_mut() {
        for (s, x) in frame.iter_mut().zip(&v.pcm[v.pos.min(v.pcm.len())..]) {
            *s = s.saturating_add(*x);
        }
        v.pos = (v.pos + frame.len()).min(v.pcm.len());
    }
}

/// Says it on the panels with a speaker, and returns once it has been heard (or `stop` is set).
/// `starts` is told how long until the first of it is heard.
pub fn speak(samples: &[i16], rate: u32, volume: f32, stop: &AtomicBool, starts: impl Fn(Duration)) {
    if samples.is_empty() {
        return;
    }
    static IDS: AtomicU64 = AtomicU64::new(1);
    let id = IDS.fetch_add(1, Ordering::Relaxed);
    let mut pcm = Vec::new();
    Down::new().run(samples, 1, rate, &mut pcm);
    Loud::new().run(&mut pcm);
    pcm.iter_mut().for_each(|s| *s = (f32::from(*s) * volume) as i16);
    let spoken = pcm.len();
    pcm.resize((spoken + VOICE_TAIL).max(VOICE_LEAST), 0);
    let tail = pcm.len() - spoken;
    // The radio is about a third of a second ahead of the panel, whose buffer comes on top.
    let wait = if radio_feeds() { Duration::from_millis(800) } else { Duration::from_millis(120) };
    VOICES.fetch_add(1, Ordering::Relaxed);
    *VOICE.lock().expect("voice") = Some(Voice { id, pcm, pos: 0 });
    starts(wait);
    let mut own: Option<(Instant, u64)> = None;
    let mut cut = false;
    loop {
        if stop.load(Ordering::Relaxed) {
            cut = true;
            break;
        }
        if VOICE.lock().expect("voice").as_ref().is_none_or(|v| v.id != id || v.pos >= v.pcm.len()) {
            break;
        }
        if radio_feeds() {
            own = None;
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let (t0, sent) = own.get_or_insert_with(|| (Instant::now(), 0));
        if Duration::from_micros(*sent * 1_000_000 / PANEL_RATE as u64).saturating_sub(t0.elapsed()) > VOICE_LEAD {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        *sent += PANEL_FRAME as u64;
        let mut frame = vec![0i16; PANEL_FRAME];
        mix_voice(&mut frame);
        push_frame(frame.into_iter().map(mulaw).collect());
    }
    if !cut {
        // The last of it is still in the panel's buffer (its silent end needn't be waited for).
        let left = if own.is_some() { VOICE_LEAD + wait } else { wait }.saturating_sub(Duration::from_millis(tail as u64 * 1000 / PANEL_RATE as u64));
        let until = Instant::now() + left;
        while Instant::now() < until && !cut {
            std::thread::sleep(Duration::from_millis(10));
            cut = stop.load(Ordering::Relaxed);
        }
    }
    {
        let mut v = VOICE.lock().expect("voice");
        if v.as_ref().is_some_and(|v| v.id == id) {
            *v = None;
        }
    }
    if cut && !radio_feeds() {
        // Quiet at once: nothing more is sent, and an empty message empties the panel's buffer.
        let mut q = PANEL_AUDIO.lock().expect("radio");
        q.0 += q.1.len() as u64;
        q.1.clear();
        q.1.push_back(Vec::new());
        drop(q);
        std::thread::sleep(Duration::from_millis(80));
    }
    VOICES.fetch_sub(1, Ordering::Relaxed);
}

/// "Switch your voice to the panel speaker", "talk through Windows" (folded): where her voice goes
/// (`Some(None)`: the other one).
pub fn voice_ask(t: &str) -> Option<Option<bool>> {
    let w: Vec<&str> = t.split(' ').filter(|x| !matches!(*x, "the" | "my" | "a" | "back" | "over" | "this")).collect();
    let (verb, rest) = w.split_first()?;
    if matches!(*verb, "talk" | "speak" | "answer") {
        let rest = rest.strip_prefix(&["to", "me"]).unwrap_or(rest);
        return matches!(rest.first()?, &("on" | "through" | "from" | "out")).then(|| place(&rest[1..])).flatten().map(Some);
    }
    let rest = if *verb == "voice" { &w[..] } else if matches!(*verb, "switch" | "move" | "put" | "send" | "change" | "route" | "swap" | "set" | "transfer" | "toggle") { rest } else { return None };
    let rest = match rest {
        ["your" | "her" | "nova" | "nova's" | "companion's" | "companion", "voice", r @ ..] | ["voice" | "yourself" | "nova", r @ ..] => r,
        _ => return None,
    };
    let named = matches!(rest.first(), Some(&("output" | "sound" | "audio" | "speaker" | "speakers")));
    let rest = if named { &rest[1..] } else { rest };
    match rest {
        [] => named.then_some(None),
        ["to" | "on" | "through" | "from" | "onto" | "out", r @ ..] => place(r).map(Some),
        _ => None,
    }
}

/// Which speaker is meant: a panel's (true) or this PC's.
fn place(rest: &[&str]) -> Option<bool> {
    let to = rest.iter().copied().filter(|x| !matches!(*x, "of" | "speaker" | "speakers" | "sound" | "audio" | "output" | "main" | "side" | "cockpit" | "default")).collect::<Vec<_>>().join(" ");
    match to.as_str() {
        "panel" | "panel's" | "panels" | "screen" | "display" | "touchscreen" | "cyd" => Some(true),
        "windows" | "system" | "pc" | "computer" | "desktop" | "pc's" | "computer's" | "headset" | "headphones" => Some(false),
        // "On the speakers" is this PC's; "on the cockpit speaker" a panel's.
        "" if rest.contains(&"cockpit") => Some(true),
        "" if rest.contains(&"speakers") => Some(false),
        _ => None,
    }
}

/// The panel stream's frames after `seq` (and the sequence number to ask from next time).
pub fn panel_frames(after: u64) -> (u64, Vec<Vec<u8>>) {
    let q = PANEL_AUDIO.lock().expect("radio");
    let end = q.0 + q.1.len() as u64;
    if !(PLAYING.load(Ordering::Relaxed) && TO_PANEL.load(Ordering::Relaxed)) && VOICES.load(Ordering::Relaxed) == 0 {
        return (end, Vec::new());
    }
    let from = after.max(q.0);
    // A panel that fell behind starts at the newest few, not a second late.
    let from = from.max(end.saturating_sub(24));
    (end, q.1.iter().skip((from - q.0) as usize).cloned().collect())
}

/// What the companion says before the station comes on, when it's just "play the radio".
pub const ANNOUNCE: &[&str] = &[
    "Now playing The People's Radio.",
    "Here's The People's Radio of Levski.",
    "Tuning in The People's Radio.",
    "The People's Radio, coming up.",
];

#[cfg(test)]
mod tests {
    #[test]
    fn songs_for_a_panel() {
        let t = |artist: &str, title: &str, lately| Track { artist: artist.into(), title: title.into(), lately };
        let v = in_order("prod", vec![t("A Producer", "Tune", false), t("Prodigy", "Omen", true), t("Prodigy", "Breathe", false), t("Prodigy", "Breathe", false)]);
        assert_eq!(v.iter().map(|x| x.title.as_str()).collect::<Vec<_>>(), ["Breathe", "Tune", "Omen"]);
        let crate::wire::Value::Str(s) = song_row(&t("An artist with quite a long name indeed", "A title that goes on | and on and on and on", true)) else { panic!() };
        assert!(s.len() <= 63 && s.ends_with("|1") && s.matches('|').count() == 2, "{s}");
        // A list that has changed since isn't asked from.
        ask_found(0, -5, "x".into());
        assert!(!songs(|s| s.asking));
    }

    #[test]
    fn the_song_out_of_the_words() {
        for t in ["to hear the cantina band", "a song by the cantina band", "I'd like to hear something by the cantina band please", "the cantina band on the people's radio", "\"the cantina band.\"", "request a song by the cantina band"] {
            assert_eq!(clean_song(t).to_lowercase(), "the cantina band", "{t}");
        }
        assert_eq!(clean_song("Around the World"), "Around the World");
        assert_eq!(clean_song("Stand by Me"), "Stand by Me");
        assert_eq!(clean_song("some"), "some");
        assert_eq!(ways_to_ask("to hear the cantina band"), ["the cantina band", "cantina band", "the cantinaband", "cantinaband", "to hear the cantina band"]);
        assert_eq!(ways_to_ask("voodoo people by the prodigy"), ["voodoo people by the prodigy", "voodoo people", "the prodigy", "prodigy"]);
        assert_eq!(ways_to_ask("for whom the bell tolls").last().unwrap(), "for whom the bell tolls");
        assert_eq!(ways_to_ask("subfocus")[0], "subfocus");
        // A station that lists it without "the".
        let desk = |s: &str| Ok(if s == "cantina band" { "Song has been submitted.".to_owned() } else { "Song not found.".to_owned() });
        assert_eq!(request_with("to hear the cantina band", desk).unwrap(), ("Song has been submitted.".to_owned(), Some("cantina band".to_owned())));
        // One that lists several of the artist's songs: one of theirs.
        let desk = |s: &str| {
            Ok(match s {
                "mad about me" => "Ambiguous input. Did you mean one of the following? Someone Else - Mad About Me -OR- The Cantina Band - Mad About Me",
                "Mad About Me" => "Ambiguous input. Did you mean one of the following? Someone Else - Mad About Me -OR- The Cantina Band - Mad About Me",
                "The Cantina Band - Mad About Me" => "Submitted.",
                _ => "Song not found.",
            }
            .to_owned())
        };
        assert_eq!(request_with("mad about me by the cantina band", desk).unwrap(), ("Submitted.".to_owned(), Some("The Cantina Band - Mad About Me".to_owned())));
        // Said as two words, titled as one, with remixes to pick from (28 December: "couldn't find hot caller").
        let desk = |t: &str| -> Result<String> {
            Ok(match t.to_lowercase().as_str() {
                "hotcaller" => "Ambiguous input. Did you mean one of the following? Tinashe - Hotcaller (Dub Remix) -OR- Tinashe - Hotcaller (VIP)",
                "hotcaller (dub remix)" | "hotcaller (vip)" => "Song has been submitted.",
                _ => "Song not found.",
            }.to_owned())
        };
        let (said, song) = request_with("hot caller", desk).unwrap();
        assert!(said.contains("submitted") && song.unwrap().contains("Hotcaller ("));
        assert_eq!(join_tries("hot caller"), ["hotcaller"]);
        assert_eq!(join_tries("the cantina band"), ["the cantinaband"]);
        assert_eq!(join_tries("chase and status"), ["chase & status"]);
        assert!(ways_to_ask("voodoo people by the prodigy").len() <= 8);
        assert_eq!(request_with("nonsense", |_| Ok("Song not found.".to_owned())).unwrap().0, "The People's Radio couldn't find nonsense.");
    }

    /// Names as speech writes them, against rows from the station's library.
    #[test]
    fn looks_a_song_up_by_its_sound() {
        const ROWS: [(&str, &str); 16] = [
            ("Andromedik", "Better With You"), ("Andromedik & Used", "Take Me [NCS Release]"), ("Andromida", "Conquer (feat. Fight The Fade)"),
            ("Approaching Nirvana", "Andromeda"), ("Asena, Cartoon, Jéja", "Howling (Andromedik Remix) [NCS Release]"),
            ("Hotcaller x Second Degree", "Communication Failure"), ("Slayer", "Raining Blood [Hotcaller Remix]"), ("The Prodigy", "Breathe [Hotcaller Speed-Dial]"),
            ("Nhato", "Past & Then (Blacklolita Remix)"), ("Chase & Status", "Blind Faith"), ("Kaskade", "Atmosphere"), ("Queen", "Don't Stop Me Now"),
            ("Orbital", "Impact (The Earth Is Burning)"), ("Daft Punk", "Around the World"), ("Daft Punk", "Harder Better"), ("The Prodigy", "Artist Fun Fact"),
        ];
        let find = |q: &str| {
            let q = q.to_lowercase();
            Ok(ROWS.iter().filter(|(a, t)| a.to_lowercase().contains(&q) || t.to_lowercase().contains(&q)).map(|(a, t)| Track { artist: (*a).into(), title: (*t).into(), lately: false }).collect::<Vec<_>>())
        };
        let got = |s: &str| look_up(s, find).into_iter().map(|t| format!("{} - {}", t.artist, t.title)).collect::<Vec<_>>();
        let a = got("some Andromedic");
        assert!(a.len() == 3 && a.iter().all(|x| x.contains("Andromedik")), "{a:?}");
        assert_eq!(got("hot caller").len(), 3);
        assert_eq!(got("Black Lolita"), ["Nhato - Past & Then (Blacklolita Remix)"]);
        assert_eq!(got("andromeda"), ["Approaching Nirvana - Andromeda"]);
        assert_eq!(got("chase and status"), ["Chase & Status - Blind Faith"]);
        assert_eq!(got("cascade"), ["Kaskade - Atmosphere"]);
        assert_eq!(got("the earth is burning"), ["Orbital - Impact (The Earth Is Burning)"]);
        assert_eq!(got("around the world by daft punk"), ["Daft Punk - Around the World"]);
        assert_eq!(got("around the world daft punk"), ["Daft Punk - Around the World"]);
        assert_eq!(got("breathe by the prodigy"), ["The Prodigy - Breathe [Hotcaller Speed-Dial]"]);
        assert_eq!(got("the prodigy"), ["The Prodigy - Breathe [Hotcaller Speed-Dial]"], "no fun facts");
        assert!(got("complete nonsense").is_empty());
        // One request goes in, for that very song.
        let asked = std::cell::RefCell::new(Vec::new());
        let desk = |s: &str| {
            asked.borrow_mut().push(s.to_owned());
            Ok("Request submitted.Request submitted.".to_owned())
        };
        let (_, song) = request_looked_up("don't stop me now by queen", desk, find).unwrap();
        assert_eq!((song.as_deref(), asked.borrow().as_slice()), (Some("Queen - Don't Stop Me Now"), ["t Stop Me Now".to_owned()].as_slice()));
        // The library out of reach: the desk alone, as before.
        assert_eq!(request_looked_up("Zardonic", |_| Ok("Request submitted.".into()), |_| anyhow::bail!("no")).unwrap().0, "Request submitted.");
    }

    /// The desk lists several songs and takes one itself: it isn't asked for another.
    #[test]
    fn one_request_queues_one_song() {
        let n = std::cell::Cell::new(0);
        let desk = |_: &str| {
            n.set(n.get() + 1);
            Ok("Ambiguous input. Did you mean one of the following? The Prodigy - Spitfire -OR- The Prodigy - Breathe Playing: The Prodigy - Breathe Request submitted.".to_owned())
        };
        assert_eq!(request_with("the prodigy", desk).unwrap(), ("Request submitted.".to_owned(), Some("The Prodigy - Breathe".to_owned())));
        assert_eq!(n.get(), 1);
        assert!(!took_it("Request submitted.Failed to submit request."));
        let page = r#"<li class="jp-playlist-current"><span class="jpl-title">Past & Then (Blacklolita Remix)</span>
<span class="jpl-artist">Nhato</span><div class="rdjbuttonrqd">REQUESTED</div></li>"#;
        assert_eq!(tracks_in(page), [Track { artist: "Nhato".into(), title: "Past & Then (Blacklolita Remix)".into(), lately: true }]);
    }

    /// Reads the station's real library (it only looks).
    #[test]
    #[ignore]
    fn the_real_library() {
        for s in ["andromedic", "hot caller", "black lolita"] {
            println!("{s}: {:?}", look_up(s, search_once));
        }
    }

    #[test]
    fn picks_songs_from_the_stations_choices() {
        let r = "Ambiguous input. Did you mean one of the following? The Prodigy - Spitfire (Sj Ocean Tribute Remix) -OR- The Prodigy - Artist Fun Fact -OR- The Prodigy - Voodoo People (Jet Remix)";
        let c = super::song_choices(r);
        assert_eq!(c, vec!["The Prodigy - Spitfire (Sj Ocean Tribute Remix)", "The Prodigy - Voodoo People (Jet Remix)"]);
        assert!(super::song_choices("Song queued: X").is_empty());
    }

    /// A tone through the AAC decoder, starting mid-frame as a stream does, in odd-sized pieces.
    #[test]
    fn decodes_aac_from_anywhere() {
        let tone: Vec<f32> = (0..88200).flat_map(|i| [0.5 * (i as f32 * 440.0 * std::f32::consts::TAU / 44100.0).sin(); 2]).collect();
        let mut enc = rusty_aac::AacEncoder::new(rusty_aac::AacEncoderConfig { bitrate_bps: 128_000, ..Default::default() });
        enc.push_pcm(&tone, 2, 44100).unwrap();
        enc.finish();
        let mut b = vec![0xFF, 0xF1, 0x12, 0xFF, 0x00, 0x55];
        while let Ok(p) = enc.next_packet() {
            b.extend(rusty_aac::write_adts_header(&rusty_aac::AdtsHeader { object_type: 2, sample_rate: 44100, channels: 2, frame_length: 7 + p.data.len(), header_len: 7 }));
            b.extend_from_slice(&p.data);
        }
        let (mut dec, mut held, mut out, mut pcm) = (super::Dec::new(true), Vec::new(), Vec::new(), Vec::new());
        for piece in b[..].chunks(777) {
            held.extend_from_slice(piece);
            let mut at = 0;
            while let Some(n) = dec.next(&held[at..], &mut pcm) {
                at += n;
                out.extend_from_slice(&pcm);
            }
            held.drain(..at);
        }
        assert_eq!((dec.channels, dec.rate), (2, 44100));
        assert!(out.len() > 160_000, "{}", out.len());
        let mid = &out[out.len() / 2..out.len() / 2 + 8820];
        let rms = (mid.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / mid.len() as f64).sqrt();
        assert!((rms - 0.5 * 32767.0 / 2f64.sqrt()).abs() < 600.0, "{rms}");
    }

    #[test]
    fn splits_run_together_names() {
        let t = super::split_tries("subfocus");
        assert!(t.iter().take(3).any(|x| x == "sub focus"), "{t:?}");
        assert!(super::split_tries("sub focus").is_empty());
        assert!(super::split_tries("prodigy").len() <= 3);
        assert!(super::not_found("Song not found."));
    }

    #[test]
    fn reads_the_hosts_browser_check() {
        let body = r#"<html><body><script>document.cookie = "humans_21909=1"; document.location.reload(true)</script></body></html>"#;
        assert_eq!(super::host_check_cookie(body).as_deref(), Some("humans_21909=1"));
        assert_eq!(super::host_check_cookie("Request queued: Zardonic"), None);
    }
    use super::*;

    #[test]
    fn muted_on_the_panels() {
        assert_eq!(channel_line(Some("2012.0")).as_deref(), Some("Channel 2012.0"));
        assert_eq!(channel_line(None), None);
        MUTED.store(true, Ordering::Relaxed);
        assert_eq!(channel_line(Some("2012.0")).as_deref(), Some("Muted. Channel 2012.0"));
        assert_eq!(channel_line(None).as_deref(), Some("Muted"));
        assert_eq!(gain(), 0.0);
        MUTED.store(false, Ordering::Relaxed);
    }

    #[test]
    fn live365_covers() {
        let t = |art: &str| serde_json::json!({"artist": "Papa Roach", "title": "Last Resort", "art": art});
        let real = "https://is1-ssl.mzstatic.com/image/x/512x512bb.jpeg";
        assert_eq!(live365_image(&t(real), "Papa Roach - Last Resort").as_deref(), Some(real));
        assert_eq!(live365_image(&t(real), "Lit - My Own Worst Enemy"), None);
        assert_eq!(live365_image(&t("https://broadcaster.live365.com/static/assets/img/blankart.jpg"), "Papa Roach - Last Resort"), None);
    }

    #[test]
    fn the_radio_comes_back_after_an_update_once() {
        let d = std::env::temp_dir().join(format!("ss-radio-note-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(!take_note(&d));
        note_if(&d, false);
        assert!(!take_note(&d), "it wasn't playing");
        note_if(&d, true);
        assert!(take_note(&d));
        assert!(!take_note(&d), "only once");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Plays the station (to the panel stream, no speakers) for 20 s and prints the waveform the
    /// panels would get, twice over with a stop between. STARSCREEN_RADIO_TEST=1 to run.
    #[test]
    #[ignore]
    fn live_waveform() {
        let dd = std::env::temp_dir().join("radiotest");
        std::fs::create_dir_all(&dd).unwrap();
        std::fs::write(dd.join("radio.json"), r#"{"output":"panel","volume":60}"#).unwrap();
        let only = std::env::var("STARSCREEN_STATION").ok();
        for round in crate::stations::STATIONS.iter().map(|s| s.key).chain(["tpr"]).filter(|k| only.as_deref().is_none_or(|o| o == *k)) {
            play_station(&dd, round);
            for i in 0..19 {
                std::thread::sleep(Duration::from_millis(500));
                if i % 9 == 0 {
                    println!("{round} {i}: {:?}, {:?}, picture {:?}, {} panel frames, levels {:?}, error {:?}", STATION.lock().unwrap(), TITLE.lock().unwrap(), ART.lock().unwrap().as_ref().map(|a| if crate::stations::by_key(round).and_then(|b| decode_art(b.logo)).is_some_and(|l| l.px == a.px) { "the logo" } else { "a cover" }), PANEL_AUDIO.lock().unwrap().0, wave_now().map(|w| w.1.chars().skip(5).take(24).collect::<String>()), ERROR.lock().unwrap());
                }
            }
        }
    }

    #[test]
    fn equaliser_finds_the_tone() {
        let rate = 44100u32;
        for (hz, want) in [(100.0f64, 0..8usize), (1000.0, 12..20), (8000.0, 24..30)] {
            let hist: Vec<f32> = (0..FFT_N).map(|i| (16000.0 * (2.0 * std::f64::consts::PI * hz * i as f64 / rate as f64).sin()) as f32).collect();
            let e = eq_bands(&hist, 0, rate, EQ_BANDS);
            let top = (0..EQ_BANDS).max_by_key(|&k| e[k]).unwrap();
            assert!(want.contains(&top), "{hz} Hz peaked in band {top}: {e:?}");
            assert!(e[top] > 50, "{e:?}");
        }
    }

    #[test]
    fn sixty_four_bands_tell_the_lows_apart() {
        let rate = 44100u32;
        let of = |hz: f64| {
            let hist: Vec<f32> = (0..FFT_LOWS).map(|i| (16000.0 * (2.0 * std::f64::consts::PI * hz * i as f64 / rate as f64).sin()) as f32).collect();
            let e = eq_bands(&hist, 0, rate, 64);
            let top = e.iter().max().copied().unwrap();
            assert!(top > 48, "{hz} Hz: {e:?}");
            // (The middle of the ones it's highest in.)
            let v: Vec<usize> = (0..64).filter(|&k| e[k] == top).collect();
            v[v.len() / 2]
        };
        // A bass line's notes, a third apart, each in a band of its own; then up to the top.
        let v: Vec<usize> = [55.0, 69.0, 87.0, 110.0, 220.0, 440.0, 1000.0, 3000.0, 9000.0, 15000.0].map(of).to_vec();
        assert!(v.windows(2).all(|w| w[1] >= w[0] + 2), "{v:?}");
        // Each where its pitch is on the scale, give or take one.
        for (hz, k) in [55.0f64, 440.0, 9000.0].into_iter().zip([v[0], v[5], v[8]]) {
            let want = (hz / 40.0).ln() / (16000.0f64 / 40.0).ln() * 64.0;
            assert!((k as f64 + 0.5 - want).abs() < 1.6, "{hz}: {k}, not {want}");
        }
    }

    #[test]
    fn a_hundred_and_twenty_eight_bands() {
        let rate = 44100u32;
        for hz in [60.0f64, 200.0, 450.0, 1000.0, 5000.0, 14000.0] {
            let hist: Vec<f32> = (0..FFT_LOWS).map(|i| (12000.0 * (2.0 * std::f64::consts::PI * hz * i as f64 / rate as f64).sin()) as f32).collect();
            let e = eq_bands(&hist, 0, rate, 128);
            assert_eq!(e.len(), 128);
            let top = *e.iter().max().unwrap();
            let v: Vec<usize> = (0..128).filter(|&k| e[k] == top).collect();
            let want = (hz / 40.0).ln() / (16000.0f64 / 40.0).ln() * 128.0;
            assert!(top > 48 && (v[v.len() / 2] as f64 + 0.5 - want).abs() < 3.5, "{hz}: {v:?}, not {want}");
        }
        // Noise comes out about level with the 32's: no step where the long stretch hands over.
        let mut x = 1u32;
        let hist: Vec<f32> = (0..FFT_LOWS).map(|_| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); (x >> 16) as f32 / 4.0 - 8192.0 }).collect();
        let mean = |v: &[u8]| v.iter().map(|x| f32::from(*x)).sum::<f32>() / v.len() as f32;
        let (a, b) = (eq_bands(&hist, 0, rate, 32), eq_bands(&hist, 0, rate, 128));
        assert!((mean(&a[16..]) - mean(&b[64..])).abs() < 5.0, "{a:?} {b:?}");
    }

    #[test]
    fn a_covers_colours() {
        let c = |r: u16, g: u16, b: u16| r >> 3 << 11 | g >> 2 << 5 | b >> 3;
        let mix = |v: &[(u16, usize)]| v.iter().flat_map(|(p, n)| vec![*p; *n]).collect::<Vec<u16>>();
        // Mostly near black, with orange and blue: both, the darker first, neither dull.
        let s = colours_of(&mix(&[(c(8, 8, 12), 800), (c(20, 60, 160), 120), (c(255, 150, 30), 80)]));
        assert_eq!(s.len(), 12, "{s}");
        let v = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).unwrap();
        assert!(v(4) > 190 && v(0) < 130 && v(6) > 230 && v(10) < 120, "{s}");
        // A grey one is silver, and one colour makes two of itself.
        assert_eq!(colours_of(&mix(&[(c(90, 90, 90), 500), (c(240, 240, 240), 500)])), "8C99B3F2F5FF");
        assert_eq!(colours_of(&mix(&[(c(200, 20, 30), 1000)])).len(), 12);
        for x in crate::stations::STATIONS.iter() {
            let art = decode_art(x.logo).unwrap();
            let s = colours_of(&art.px);
            println!("{} {s}", x.key);
            assert!(s.len() >= 12 && s.len() <= 30 && s.len() % 6 == 0, "{}: {s}", x.key);
        }
    }

    #[test]
    fn bands_follow_the_pitch() {
        let rate = 44100u32;
        let tone = |hz: f64| -> [u8; 3] {
            let pcm: Vec<i16> = (0..rate as usize / 2).flat_map(|i| {
                let v = (12000.0 * (2.0 * std::f64::consts::PI * hz * i as f64 / rate as f64).sin()) as i16;
                [v, v]
            }).collect();
            LEVELS.lock().unwrap().clear();
            let (mut bars, mut acc) = (0u64, Acc::default());
            note_levels(&pcm, 2, rate, Duration::ZERO, &mut bars, &mut acc);
            LEVELS.lock().unwrap().back().unwrap().2
        };
        let lo = tone(60.0);
        assert!(lo[0] > lo[1] && lo[0] > lo[2], "{lo:?}");
        let hi = tone(8000.0);
        assert!(hi[2] > hi[0] && hi[2] > hi[1], "{hi:?}");
        let mid = tone(800.0);
        assert!(mid[1] > mid[0] && mid[1] > mid[2], "{mid:?}");
    }

    #[test]
    fn icy_metadata_comes_out_of_the_audio() {
        let mut stream = vec![1u8; 8];
        let meta = b"StreamTitle='Levski Nights';";
        let blocks = meta.len().div_ceil(16);
        stream.push(blocks as u8);
        stream.extend_from_slice(meta);
        stream.resize(9 + blocks * 16, 0);
        stream.extend_from_slice(&[2u8; 8]);
        stream.push(0);
        stream.extend_from_slice(&[3u8; 4]);
        let mut icy = Icy::new(8);
        let (mut audio, mut title) = (Vec::new(), None);
        for chunk in stream.chunks(5) {
            icy.feed(chunk, &mut audio, &mut title);
        }
        assert_eq!(title.as_deref(), Some("Levski Nights"));
        assert_eq!(audio, [[1u8; 8], [2u8; 8]].concat().into_iter().chain([3u8; 4]).collect::<Vec<_>>());
    }

    #[test]
    fn the_shoutcast_server_behind_a_stream() {
        assert_eq!(dnas_base("https://us1.streamingpulse.com/ssl/7058").as_deref(), Some("http://us1.streamingpulse.com:7058"));
        assert_eq!(dnas_base("http://radio.example:8000/stream").as_deref(), Some("http://radio.example:8000"));
        assert_eq!(dnas_base("https://radio.example/live.mp3"), None);
    }

    #[test]
    fn the_players_own_picture() {
        let r = serde_json::json!({"artist": "The People's Radio News", "title": "NewsBrief - Levski Rejects Relocation", "image": "tmp/images/the.people.s.radio.news.jpg"});
        assert_eq!(player_image(&r, "The People's Radio News - NewsBrief - Levski Rejects Relocation").as_deref(), Some("tmp/images/the.people.s.radio.news.jpg"));
        assert_eq!(player_image(&r, "Someone Else - Another Song"), None);
        let d = serde_json::json!({"artist": "We Are Magonia", "title": "From Outer Space, With Love", "image": "tmp/images/default.jpg"});
        assert_eq!(player_image(&d, "We Are Magonia - From Outer Space, With Love"), None);
    }

    #[test]
    fn station_shows_are_not_albums() {
        let st = "The People's Radio of Levski";
        assert!(station_segment("The People's Radio - SpaceWeather", st));
        assert!(!station_segment("Noisia - Tentacles", st));
        assert!(!station_segment("Radio - Song", st));
        assert!(!station_segment("SpaceWeather", st));
    }

    #[test]
    fn cover_art_only_for_a_real_match() {
        assert!(fits("Daft Punk", "Daft Punk"));
        assert!(fits("Around the World", "Around the World (Radio Edit)"));
        assert!(!fits("The People's Radio News", "Radio Ga Ga"));
    }

    #[test]
    fn where_it_plays() {
        for (t, want) in [
            ("switch the radio to the panel speaker", (Some(true), false)), ("move the music to the panel", (Some(true), false)),
            ("put the radio on the side panel", (Some(true), false)), ("radio to the panel", (Some(true), false)),
            ("play the radio through the panel's speaker", (Some(true), true)), ("play some music on the panel", (Some(true), true)),
            ("switch the radio to windows", (Some(false), false)), ("switch the radio back to system", (Some(false), false)),
            ("put the radio on my pc speakers", (Some(false), false)), ("change the radio output to the system speakers", (Some(false), false)),
            ("switch the radio output", (None, false)), ("change the radio speaker", (None, false)), ("switch the music back to the main speakers", (Some(false), false)),
        ] {
            assert_eq!(super::output_ask(t), Some(want), "{t}");
        }
        for t in ["play the radio", "put the star map on the panel", "switch the radio", "play radio ga ga", "put the radio on", "turn the radio down", "play music from the panel show",
                  "switch to the panel", "play panel by panel on the radio", "set the radio to 305.5", "music off", "radio on", "change the music"] {
            assert_eq!(super::output_ask(t), None, "{t}");
        }
    }

    #[test]
    fn music_for_a_small_speaker() {
        let tone = |hz: f32, amp: f32| (0..32000).map(|i| ((i as f32 * 2.0 * std::f32::consts::PI * hz / 16000.0).sin() * amp) as i16).collect::<Vec<_>>();
        let rms = |v: &[i16]| (v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
        let run = |mut v: Vec<i16>| { super::Loud::new().run(&mut v); v };
        // Quiet music comes up to the level; loud music stays under the top, from its first beat.
        assert!((10000.0..12000.0).contains(&rms(&run(tone(1000.0, 4000.0))[24000..])));
        let loud = run(tone(1000.0, 32000.0));
        assert!(loud.iter().all(|v| v.abs() <= 24100), "{:?}", loud.iter().max());
        // Deep bass under it doesn't push it down, and silence stays silent.
        let both: Vec<i16> = tone(45.0, 20000.0).iter().zip(tone(1000.0, 5000.0)).map(|(a, b)| a + b).collect();
        assert!(rms(&run(both)[24000..]) > 9000.0);
        assert!(run(vec![0; 4000]).iter().all(|v| *v == 0));
        // What a dump of a station does (LOUD_IN: raw 16-bit mono at 16 kHz).
        if let (Ok(i), Ok(o)) = (std::env::var("LOUD_IN"), std::env::var("LOUD_OUT")) {
            let v = std::fs::read(i).unwrap().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            std::fs::write(o, run(v).iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        }
    }

    #[test]
    fn mulaw_and_downmix() {
        assert_eq!(mulaw(0), 0xFF);
        assert_eq!(mulaw(32767), 0x80);
        assert_eq!(mulaw(-32768), 0x00);
        let pcm: Vec<i16> = (0..4410).flat_map(|i| {
            let v = ((i as f32 * 2.0 * std::f32::consts::PI * 440.0 / 44100.0).sin() * 10000.0) as i16;
            [v, v]
        }).collect();
        let mut d = Down::new();
        let mut out = Vec::new();
        d.run(&pcm, 2, 44100, &mut out);
        assert!((out.len() as i32 - 1600).abs() <= 1, "{}", out.len());
        assert!(out.iter().any(|v| *v > 7000));
    }

    #[test]
    #[ignore] // needs /tmp/radio.bin, a few seconds of the station
    fn decodes_the_station() {
        let raw = std::fs::read("/tmp/radio.bin").unwrap();
        let mut icy = Icy::new(8192);
        let (mut mp3, mut title) = (Vec::new(), None);
        icy.feed(&raw, &mut mp3, &mut title);
        let mut dec = nanomp3_core::Decoder::new();
        let mut pcm = vec![0i16; nanomp3_core::MAX_SAMPLES_PER_FRAME];
        let (mut at, mut frames, mut rate) = (0, 0, 0);
        while mp3.len() - at > 2048 {
            let (used, r) = dec.decode(&mp3[at..], &mut pcm);
            at += used.max(1);
            if let Ok(i) = r {
                frames += 1;
                rate = i.sample_rate;
            }
        }
        println!("title {title:?}, {frames} frames at {rate} Hz");
        assert!(frames > 100 && rate == 44100);
    }

    #[test]
    fn her_voice_on_a_panel() {
        use std::sync::Arc;
        let tone: Vec<i16> = (0..24_000).map(|i| ((i as f32 * 0.12).sin() * 8000.0) as i16).collect();
        // A second of it, and what a panel is sent meanwhile.
        let run = |cut_ms: Option<u64>| {
            let stop = Arc::new(AtomicBool::new(false));
            let (tone, s) = (tone.clone(), Arc::clone(&stop));
            let mut seq = panel_frames(0).0;
            let t0 = Instant::now();
            let h = std::thread::spawn(move || speak(&tone, 24_000, 1.0, &s, |w| assert_eq!(w.as_millis(), 120)));
            let mut got: Vec<(Duration, Vec<u8>)> = Vec::new();
            while !h.is_finished() {
                if cut_ms.is_some_and(|c| t0.elapsed() > Duration::from_millis(c)) {
                    stop.store(true, Ordering::Relaxed);
                }
                let (n, f) = panel_frames(seq);
                seq = n;
                got.extend(f.into_iter().map(|f| (t0.elapsed(), f)));
                std::thread::sleep(Duration::from_millis(5));
            }
            h.join().unwrap();
            (t0.elapsed().as_millis(), got)
        };
        let (ms, got) = run(None);
        let sent: usize = got.iter().map(|g| g.1.len()).sum();
        // All of it and its silent end, the first of it enough for the panel to start on.
        assert!((16_000 + VOICE_TAIL - 400..=16_000 + VOICE_TAIL + 400).contains(&sent), "{sent}");
        // (Counted from the first message, and generously: a build machine can be slow to start.)
        let early: usize = got.iter().filter(|g| (g.0 - got[0].0).as_millis() < 100).map(|g| g.1.len()).sum();
        assert!(early >= 6800, "{early}");
        assert!(ms >= 1050, "{ms} ms");
        assert!(got[4].1.iter().any(|b| *b != mulaw(0)) && got.last().unwrap().1.iter().all(|b| *b == mulaw(0)));
        // Cut short: over at once, the last message an empty one.
        let (_, got) = run(Some(300));
        let sent: usize = got.iter().map(|g| g.1.len()).sum();
        assert!(sent < 16_000 && got.last().unwrap().1.is_empty(), "{sent}");
        assert_eq!(VOICES.load(Ordering::Relaxed), 0);
        // With the radio on the panel too, into its own messages.
        *VOICE.lock().unwrap() = Some(Voice { id: 0, pcm: vec![1000; 500], pos: 0 });
        let mut f = vec![32_000i16; PANEL_FRAME];
        mix_voice(&mut f);
        assert!(f.iter().all(|s| *s == i16::MAX));
        let mut f = vec![-100i16; PANEL_FRAME];
        mix_voice(&mut f);
        assert_eq!((f[0], f[99], f[100]), (900, 900, -100));
        *VOICE.lock().unwrap() = None;
    }
}
