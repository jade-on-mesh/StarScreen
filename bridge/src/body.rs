//! The on-foot body: your character as a hologram, from the game's own models. Female or male from
//! the character you made (the newest file in the game's customcharacters folder, unless set in
//! Options), wearing what Game.log says you put on (body, head, undersuit, helmet, armour), each
//! point tagged with the part of the body it's on so a panel lights injuries where they are.
//! Sent as picture kind 5: rows of x, y, z (model units ×64, z up, the front facing −y), facing,
//! light, part (1 head, 2 torso, 3 left arm, 4 right arm, 5 left leg, 6 right leg).
//! The models stay on this PC: only the points go to the panels, on the local network.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::gamelog::LogEvent;
use crate::planet::PlanetTex;

/// The character's sex as the game files have it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sex {
    Female,
    Male,
}

impl Sex {
    pub fn word(self) -> &'static str {
        match self {
            Sex::Female => "female",
            Sex::Male => "male",
        }
    }
}

// The GUIDs in a character file (bytes 8..24 of its contents) that say which body it's built on.
const FEMALE: [u8; 16] = [0xad, 0x4c, 0xb0, 0xef, 0x94, 0x4a, 0x79, 0xd0, 0x53, 0xc2, 0xd3, 0xb4, 0x58, 0x25, 0x38, 0xad];
const MALE: [u8; 16] = [0x61, 0x4a, 0x6b, 0x14, 0xd5, 0x39, 0xf4, 0x25, 0x49, 0x8a, 0xb6, 0xdf, 0x86, 0xa4, 0x99, 0xa9];

/// From the newest character file (.chf: 16 bytes, then zstd) in the channels' customcharacters.
pub fn sex_from_files(channel_dirs: &[PathBuf]) -> Option<Sex> {
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    for d in channel_dirs {
        let dir = d.join("user").join("client").join("0").join("customcharacters");
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("chf")) {
                if let Ok(t) = e.metadata().and_then(|m| m.modified()) {
                    if newest.as_ref().is_none_or(|(n, _)| t > *n) {
                        newest = Some((t, p));
                    }
                }
            }
        }
    }
    sex_of_chf(&std::fs::read(newest?.1).ok()?)
}

pub fn sex_of_chf(b: &[u8]) -> Option<Sex> {
    use std::io::Read;
    let mut out = Vec::new();
    let mut dec = ruzstd::decoding::StreamingDecoder::new(b.get(16..)?).ok()?;
    let mut buf = [0u8; 64];
    let n = dec.read(&mut buf).ok()?;
    out.extend_from_slice(&buf[..n]);
    let g: [u8; 16] = out.get(8..24)?.try_into().ok()?;
    if g == FEMALE {
        Some(Sex::Female)
    } else if g == MALE {
        Some(Sex::Male)
    } else {
        None
    }
}

/// What's worn, port -> item class, from Game.log.
#[derive(Default)]
pub struct Worn {
    pub ports: BTreeMap<String, String>,
    pub rev: u32,
    /// Seen before it was known who you are (the log so far, when StarScreen starts mid-game).
    waiting: Vec<LogEvent>,
}

impl Worn {
    /// Something from the log, in order. Kept until your handle is known: the game writes what
    /// you're wearing only when you put it on or join, so it must not be missed.
    pub fn hear(&mut self, e: &LogEvent) {
        if matches!(e, LogEvent::Attached { .. } | LogEvent::JoinPu { .. }) {
            self.waiting.push(e.clone());
        }
    }

    /// Works out what's worn from what was heard, once it's known who you are.
    pub fn settle(&mut self, handle: &str) {
        if handle.is_empty() {
            return;
        }
        for e in std::mem::take(&mut self.waiting) {
            self.note_log(&e, handle);
        }
    }

    pub fn note_log(&mut self, e: &LogEvent, handle: &str) {
        match e {
            LogEvent::Attached { actor, class, port, .. } if !handle.is_empty() && actor.eq_ignore_ascii_case(handle) => {
                // On the body: armour, clothes (shirt, jacket, trousers, shoes, gloves, hat) and
                // the backpack. Not a helmet clipped to the hip (helmethook) or held in a hand.
                let worn = port == "Body_ItemPort"
                    || port == "Head_ItemPort"
                    || port == "Hat_ItemPort"
                    || port == "Hair_ItemPort"
                    || port == "Beard_ItemPort"
                    || port.eq_ignore_ascii_case("backpack")
                    || port.starts_with("Armor_")
                    || port.starts_with("Clothing_");
                if !worn {
                    return;
                }
                // "Default" is the game emptying the slot (taking it off).
                let class = class.to_lowercase();
                if class == "default" {
                    if self.ports.remove(port).is_some() {
                        self.rev += 1;
                    }
                } else if self.ports.get(port) != Some(&class) {
                    self.ports.insert(port.clone(), class);
                    self.rev += 1;
                }
            }
            LogEvent::JoinPu { .. } => {
                if !self.ports.is_empty() {
                    self.ports.clear();
                    self.rev += 1;
                }
            }
            _ => {}
        }
    }
}

/// The part of the body a point at (x, z) is on, in a body `h` tall from `z0` (A-pose, x to the
/// character's left).
fn region(x: f32, z: f32, z0: f32, h: f32) -> u8 {
    let t = (z - z0) / h;
    if t > 0.86 {
        1
    } else if t < 0.47 {
        if x > 0.0 { 5 } else { 6 }
    } else if x.abs() > 0.115 * h {
        if x > 0.0 { 3 } else { 4 }
    } else {
        2
    }
}

/// A rigid model's triangles in the model's own frame: each part's vertices moved to where its node
/// sits (the node tree is in the .cga; the triangles say which node they belong to).
fn place_parts(cga: &[u8], m: crate::scfiles::IvoMesh) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    use crate::scfiles as sc;
    let nodes = sc::nodes(cga).unwrap_or_default();
    // Each node's place in the whole model: its parents' places, then its own.
    let mut world: Vec<Option<(sc::Q, sc::V3)>> = vec![None; nodes.len()];
    fn get(i: usize, nodes: &[sc::Node], w: &mut Vec<Option<(sc::Q, sc::V3)>>, depth: u32) -> (sc::Q, sc::V3) {
        if let Some(x) = w[i] {
            return x;
        }
        let n = &nodes[i];
        let local = (n.q, n.p);
        let x = if n.parent < 0 || n.parent as usize >= nodes.len() || n.parent as usize == i || depth > 100 {
            local
        } else {
            let pa = get(n.parent as usize, nodes, w, depth + 1);
            let r = sc::qrot(pa.0, local.1);
            (sc::qnorm(sc::qmul(pa.0, local.0)), [pa.1[0] + r[0], pa.1[1] + r[1], pa.1[2] + r[2]])
        };
        w[i] = Some(x);
        x
    }
    let by_obj: std::collections::HashMap<i32, (sc::Q, sc::V3)> =
        (0..nodes.len()).map(|i| (nodes[i].obj, get(i, &nodes, &mut world, 0))).collect();
    let mut out = m.pos.clone();
    let mut moved = vec![false; out.len()];
    for (t, obj) in &m.tri {
        let Some(x) = by_obj.get(obj) else { continue };
        for &i in t {
            let i = i as usize;
            if !moved[i] {
                moved[i] = true;
                let r = sc::qrot(x.0, m.pos[i]);
                out[i] = [r[0] + x.1[0], r[1] + x.1[1], r[2] + x.1[2]];
            }
        }
    }
    (out, m.tri.into_iter().map(|(t, _)| t).collect())
}

/// Turns each arm down about its shoulder until it hangs about 12° out from the body, from whatever
/// pose the model is in (T or A). Blended in over the shoulder, so it bends there instead of tearing.
fn lower_arms(pos: &mut [[f32; 3]], cx: f32, z0: f32, h: f32) {
    let sx = 0.10 * h; // shoulder joint, out from the middle
    let sz = z0 + 0.80 * h;
    let smooth = |e0: f32, e1: f32, x: f32| {
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    // Points that are arm: out past the shoulder, above the hips.
    let w = |v: &[f32; 3]| smooth(0.085 * h, 0.125 * h, (v[0] - cx).abs()) * smooth(0.56 * h, 0.62 * h, v[2] - z0);
    for side in [1.0f32, -1.0] {
        // Where the arm points now: from the shoulder to its farthest point.
        let tip = pos
            .iter()
            .filter(|v| (v[0] - cx) * side > 0.0 && w(v) > 0.99)
            .max_by(|a, b| ((a[0] - cx) * side).total_cmp(&((b[0] - cx) * side)));
        let Some(tip) = tip.copied() else { continue };
        let now = (tip[2] - sz).atan2((tip[0] - cx) * side - sx); // 0 straight out, negative down
        let want = -(90f32 - 12.0).to_radians();
        let turn = want - now;
        if turn.abs() < 0.05 {
            continue;
        }
        for v in pos.iter_mut() {
            if (v[0] - cx) * side <= 0.0 {
                continue;
            }
            let a = turn * w(v);
            if a == 0.0 {
                continue;
            }
            let (s, c) = a.sin_cos();
            let x = (v[0] - cx) * side - sx;
            let z = v[2] - sz;
            v[0] = cx + side * (sx + x * c - z * s);
            v[2] = sz + x * s + z * c;
        }
    }
}

pub const BODY_SURFACE: usize = 18000;
pub const BODY_FOLDS: usize = 4000;
/// Of those, what hair (and a beard) gets when there is any. It's made of thousands of strands,
/// more triangles than the rest of the body together: by area it would take the clothes' points.
const HAIR_SURFACE: usize = 3000;
/// Marks a point as hair, above its part: the panels draw the hair behind the face fainter.
const HAIR: u16 = 0x100;
/// Marks a point as the backpack's: fainter too, being behind you.
const PACK: u16 = 0x200;
/// Its triangles' part while the points are made: no part of the body.
const PACK_PART: u8 = 16;

fn mark_pack(parts: &mut [u16]) {
    for p in parts.iter_mut().filter(|p| **p == u16::from(PACK_PART)) {
        *p = PACK;
    }
}

/// Hair or a beard, by where the game keeps their models.
fn is_hair(path: &str) -> bool {
    let p = path.to_lowercase();
    let name = p.rsplit('/').next().unwrap_or("").to_owned();
    p.contains("/hair") || p.contains("/facialhair/") || name.contains("hair")
}

/// Builds the body's points from the worn models (`paths`: .skin paths as the game writes them).
pub fn build(files: &crate::rig::Files, paths: &[String], rev: i32) -> anyhow::Result<PlanetTex> {
    let mut pos: Vec<[f32; 3]> = Vec::new();
    let mut tri: Vec<[u32; 3]> = Vec::new();
    // Rigid pieces (a backpack: .cga), hung on a bone in the game; placed on the back below.
    let mut rigid: Vec<(Vec<[f32; 3]>, Vec<[u32; 3]>)> = Vec::new();
    let mut hair: Vec<[u32; 3]> = Vec::new();
    for p in paths {
        let file = format!("{p}m");
        let lp = p.to_lowercase();
        if lp.ends_with(".cga") || lp.ends_with(".cgf") {
            let Some(cga) = files.get(p) else { continue };
            let Some(b) = files.get(&file).or_else(|| files.get(p)) else { continue };
            match crate::scfiles::mesh(&b) {
                Ok(m) => rigid.push(place_parts(&cga, m)),
                Err(e) => tracing::debug!("body: {file}: {e:#}"),
            }
            continue;
        }
        let Some(b) = files.get(&file).or_else(|| files.get(p)) else {
            tracing::debug!("body: no {file}");
            continue;
        };
        match crate::scfiles::skin_mesh(&b) {
            Ok((v, t)) => {
                let base = pos.len() as u32;
                pos.extend(v);
                let to = if is_hair(p) { &mut hair } else { &mut tri };
                to.extend(t.into_iter().map(|t| t.map(|i| i + base)));
            }
            Err(e) => tracing::debug!("body: {file}: {e:#}"),
        }
    }
    if tri.is_empty() {
        anyhow::bail!("none of the body's models could be read");
    }
    let (px, n) = points(pos, tri, rigid, hair, rev);
    Ok(PlanetTex { kind: 5, rev, w: n as u16, h: 6, lat0: 0.0, lon0: 0.0, dlat: 0.0, dlon: 0.0, px: Arc::new(px) })
}

type Rigid = (Vec<[f32; 3]>, Vec<[u32; 3]>);

/// The points of the pieces put together: (rows of x, y, z, facing, light, part; how many).
fn points(mut pos: Vec<[f32; 3]>, mut tri: Vec<[u32; 3]>, mut rigid: Vec<Rigid>, hair: Vec<[u32; 3]>, rev: i32) -> (Vec<u16>, usize) {
    // The game's characters face +y, their right hand towards +x. The panels look from −y: turned
    // round, they face you, their left on your right.
    for v in &mut pos {
        (v[0], v[1]) = (-v[0], -v[1]);
    }
    // A backpack lies on its back in its own frame: the side against you at z 0, its top towards +y.
    for v in rigid.iter_mut().flat_map(|r| r.0.iter_mut()) {
        *v = [-v[0], v[2], v[1]];
    }
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for v in &pos {
        for k in 0..3 {
            lo[k] = lo[k].min(v[k]);
            hi[k] = hi[k].max(v[k]);
        }
    }
    let h = (hi[2] - lo[2]).max(0.1);
    // A backpack against the back (the body faces −y, so its back is towards +y): centred across,
    // its top at the shoulders, its flat side on the furthest-back point of the torso.
    let worn = tri.len();
    for (rp, rt) in rigid {
        let (mut rlo, mut rhi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for v in &rp {
            for k in 0..3 {
                rlo[k] = rlo[k].min(v[k]);
                rhi[k] = rhi[k].max(v[k]);
            }
        }
        let biggest = (0..3).map(|k| rhi[k] - rlo[k]).fold(0.0f32, f32::max);
        if rp.is_empty() || rhi[2] - rlo[2] > h || biggest < 0.11 * h {
            continue; // not a sensible size (only a strap or buckle of it was read)
        }
        let back = pos
            .iter()
            .filter(|v| (v[2] - lo[2]) / h > 0.55 && (v[2] - lo[2]) / h < 0.8 && v[0].abs() < 0.12 * h)
            .map(|v| v[1])
            .fold(f32::MIN, f32::max);
        let back = if back > f32::MIN { back } else { (lo[1] + hi[1]) / 2.0 };
        let cx = (lo[0] + hi[0]) / 2.0;
        let off = [cx - (rlo[0] + rhi[0]) / 2.0, back, lo[2] + 0.82 * h - rhi[2]];

        let base = pos.len() as u32;
        pos.extend(rp.iter().map(|v| [v[0] + off[0], v[1] + off[1], v[2] + off[2]]));
        tri.extend(rt.into_iter().map(|t| t.map(|i| i + base)));
    }
    let centre = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    let k = 254.0 / h;
    let tagged: Vec<([u32; 3], u8)> = tri
        .iter()
        .enumerate()
        .map(|(k, t)| {
            if k >= worn {
                return (*t, PACK_PART);
            }
            let c = t.iter().fold([0.0f32; 3], |a, &i| [a[0] + pos[i as usize][0] / 3.0, a[1] + pos[i as usize][1] / 3.0, a[2] + pos[i as usize][2] / 3.0]);
            (*t, region(c[0] - centre[0], c[2], lo[2], h))
        })
        .collect();
    // The models are in the pose they're made in, arms out: lower the arms to the sides (parts were
    // tagged above, in that pose).
    lower_arms(&mut pos, centre[0], lo[2], h);
    let upos: Vec<[f32; 3]> = pos.iter().map(|v| [0, 1, 2].map(|i| (v[i] - centre[i]) * k)).collect();
    if hair.is_empty() {
        let (mut px, n, _) = crate::holo::points_in(upos, &[], tagged, rev, BODY_SURFACE, BODY_FOLDS, true, 0);
        mark_pack(&mut px[5 * n..]);
        return (px, n);
    }
    let strands = hair.into_iter().map(|t| (t, 1u8)).collect();
    let (mut a, na, _) = crate::holo::points_in(upos.clone(), &[], tagged, rev, BODY_SURFACE - HAIR_SURFACE, BODY_FOLDS, true, 0);
    mark_pack(&mut a[5 * na..]);
    // (Spread over the strands, not along their edges: those come out as blots.)
    let (mut b, nb, _) = crate::holo::points_in(upos, &[], strands, rev, HAIR_SURFACE, 0, true, 0);
    for p in &mut b[5 * nb..6 * nb] {
        *p |= HAIR;
    }
    // Strands lie in each other's shade, which leaves long hair fainter than the skin under it.
    for p in &mut b[4 * nb..5 * nb] {
        *p = 100 + (*p & 0xFF) / 2;
    }
    let mut px = Vec::with_capacity(a.len() + b.len());
    for row in 0..6 {
        px.extend_from_slice(&a[row * na..(row + 1) * na]);
        px.extend_from_slice(&b[row * nb..(row + 1) * nb]);
    }
    (px, na + nb)
}

/// The bridge's body: what's worn, the character's sex, and the points once built (on a thread of
/// its own: reading the models takes a few seconds).
pub struct Body {
    pub worn: Worn,
    built_for: Option<(Sex, u32)>,
    pub points: Arc<Mutex<Option<Arc<PlanetTex>>>>,
    busy: Arc<Mutex<bool>>,
    rev: i32,
}

impl Body {
    pub fn new() -> Self {
        Body { worn: Worn::default(), built_for: None, points: Arc::new(Mutex::new(None)), busy: Arc::new(Mutex::new(false)), rev: 0x5000 }
    }

    /// Rebuilds when what's worn or the sex changed (and the game's data is at hand).
    pub fn tick(&mut self, sex: Sex, p4k: Option<&Path>) {
        if self.built_for == Some((sex, self.worn.rev)) || *self.busy.lock().expect("body") {
            return;
        }
        let (Some(p4k), Some(gd)) = (p4k, crate::gamedata::current()) else { return };
        self.built_for = Some((sex, self.worn.rev));
        self.rev += 1;
        // The worn models, the body and head first; without a Game.log list yet, the bare body.
        let order = [
            "Body_ItemPort", "Head_ItemPort", "Armor_Undersuit", "Clothing_Legs", "Clothing_Feet", "Clothing_Torso_0",
            "Clothing_Torso_1", "Clothing_Hands", "Armor_Legs", "Armor_Torso", "Armor_Arms", "Armor_Helmet", "Hat_ItemPort",
            "Armor_Backpack", "backpack", "Beard_ItemPort", "Hair_ItemPort",
        ];
        // A helmet covers the hair and beard, as it does in the game.
        let helmet = self.worn.ports.contains_key("Armor_Helmet");
        let mut paths: Vec<String> = Vec::new();
        for port in order {
            if helmet && matches!(port, "Hair_ItemPort" | "Beard_ItemPort") {
                continue;
            }
            if let Some(class) = self.worn.ports.get(port) {
                if let Some((_, f, m)) = gd.wearables.get(class) {
                    let p = if sex == Sex::Female { f } else { m };
                    if !p.is_empty() {
                        paths.push(p.clone());
                    }
                }
            }
        }
        // Game.log doesn't list the head the character customiser gives you: the game's own head
        // for this sex, unless a helmet hides it.
        let has_head = paths.iter().any(|p| !is_hair(p) && (p.to_lowercase().contains("/heads/") || p.to_lowercase().contains("_head")));
        if !has_head && !self.worn.ports.contains_key("Armor_Helmet") {
            if let Some((_, f, m)) = gd.wearables.get("pu_protos_head") {
                let p = if sex == Sex::Female { f } else { m };
                if !p.is_empty() {
                    paths.push(p.clone());
                }
            }
        }
        if !paths.iter().any(|p| p.contains("/body/")) {
            let bare = gd.wearables.get("body_01_nomagicpocket").map(|(_, f, m)| if sex == Sex::Female { f.clone() } else { m.clone() });
            paths.insert(0, bare.filter(|p| !p.is_empty()).unwrap_or_else(|| default_body(sex).to_owned()));
        }
        let (out, busy, rev, p4k) = (Arc::clone(&self.points), Arc::clone(&self.busy), self.rev, p4k.to_path_buf());
        *busy.lock().expect("body") = true;
        std::thread::spawn(move || {
            let t = std::time::Instant::now();
            match crate::rig::Files::open(&p4k).and_then(|f| build(&f, &paths, rev)) {
                Ok(pt) => {
                    tracing::info!("body hologram ready in {:.1} s ({} models, {} points)", t.elapsed().as_secs_f32(), paths.len(), pt.w);
                    *out.lock().expect("body") = Some(Arc::new(pt));
                }
                Err(e) => tracing::warn!("body hologram: {e:#}"),
            }
            *busy.lock().expect("body") = false;
        });
    }
}

fn default_body(sex: Sex) -> &'static str {
    match sex {
        Sex::Female => "objects/characters/human/female_v2/body/f_body_01.skin",
        Sex::Male => "objects/characters/human/male_v7/body/m_body_01.skin",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Your hair from the log: on, gone under a helmet, and never mistaken for a head.
    #[test]
    fn hair_is_worn_and_told_from_a_head() {
        let mut w = Worn::default();
        let at = |port: &str, class: &str| LogEvent::Attached { actor: "Jade".into(), class: class.into(), id: 0, port: port.into() };
        w.note_log(&at("Hair_ItemPort", "hair_65"), "Jade");
        w.note_log(&at("Eyebrow_ItemPort", "brows_003"), "Jade");
        assert_eq!(w.ports.get("Hair_ItemPort").map(String::as_str), Some("hair_65"));
        assert_eq!(w.ports.len(), 1);
        assert!(is_hair("Objects/Characters/Human/heads/shared/hair_v2/sc/female/f_hair_65.skin"));
        assert!(is_hair("Objects/Characters/Human/heads/shared/facialhair/sc/male/m_facial_hair_019.skin"));
        assert!(!is_hair("Objects/Characters/Human/heads/female/pu/protos_human_female_face_t1_pu/protos_human_female_face_t1_pu_head.skin"));
    }

    /// The hair's points come out of the same total, and the clothes keep nearly all of theirs.
    #[test]
    fn hair_keeps_to_its_share() {
        // A box of a body, and hair of many small blades on top.
        let (mut pos, mut tri, mut hair) = (Vec::new(), Vec::new(), Vec::new());
        for z in 0..18 {
            for k in 0..24 {
                let a = k as f32 / 24.0 * std::f32::consts::TAU;
                pos.push([0.15 * a.cos(), 0.1 * a.sin(), z as f32 / 10.0]);
                if z > 0 {
                    let (i, j) = (z * 24 + k, z * 24 + (k + 1) % 24);
                    tri.extend([[i - 24, j - 24, j], [i - 24, j, i]]);
                }
            }
        }
        for k in 0..3000 {
            let a = k as f32 * 2.4;
            let b = pos.len() as u32;
            let (x, y) = (0.12 * a.cos(), 0.12 * a.sin());
            pos.extend([[x, y, 1.75], [x * 1.05, y * 1.05, 1.6], [x, y + 0.01, 1.6]]);
            hair.push([b, b + 1, b + 2]);
        }
        let (px, n) = points(pos.clone(), tri.clone(), Vec::new(), hair, 1);
        let (_, bare) = points(pos, tri, Vec::new(), Vec::new(), 1);
        assert_eq!(px.len(), n * 6);
        assert!(n <= BODY_SURFACE + BODY_FOLDS && bare <= BODY_SURFACE + BODY_FOLDS);
        assert_eq!(px[5 * n..].iter().filter(|p| **p == 1 | HAIR).count(), HAIR_SURFACE);
    }

    /// Pictures from real models: HAIR_DIR=<folder of .bin meshes> cargo test -- --ignored hair_from
    #[test]
    #[ignore]
    fn hair_from_real_models() {
        let dir = std::env::var("HAIR_DIR").unwrap();
        // A backpack as the game has it (<name>.cga and .cgam), if there's one here.
        let pack = std::fs::read(format!("{dir}/pack.cga")).ok().zip(std::fs::read(format!("{dir}/pack.cgam")).ok()).map(|(a, m)| place_parts(&a, crate::scfiles::mesh(&m).unwrap()));
        let read = |k: &str| {
            let b = std::fs::read(format!("{dir}/{k}.bin")).unwrap();
            let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
            let (nv, nt) = (u(0) as usize, u(4) as usize);
            let v: Vec<[f32; 3]> = (0..nv).map(|i| [0, 1, 2].map(|k| f32::from_bits(u(8 + i * 12 + k * 4)))).collect();
            let t: Vec<[u32; 3]> = (0..nt).map(|i| [0, 1, 2].map(|k| u(8 + nv * 12 + i * 12 + k * 4))).collect();
            (v, t)
        };
        if let Some((v, t)) = &pack {
            assert!(v.iter().any(|p| p[1] > 0.3), "a backpack's true size");
            let box_ = |f: fn(f32, f32) -> f32, z: f32| v.iter().fold([z; 3], |a, p| [0, 1, 2].map(|k| f(a[k], p[k])));
            println!("pack: {} corners, {} triangles, {:?} to {:?}", v.len(), t.len(), box_(f32::min, 9.0), box_(f32::max, -9.0));
        }
        for h in ["", "hair_65", "hair_02", "hair_27", "pack"] {
            let (mut pos, mut tri, mut hair) = (Vec::new(), Vec::new(), Vec::new());
            for k in ["body_01_nomagicpocket", "pu_protos_head", h] {
                if k.is_empty() || k == "pack" { continue }
                let (v, t) = read(k);
                let base = pos.len() as u32;
                pos.extend(v);
                if k == h { &mut hair } else { &mut tri }.extend(t.into_iter().map(|t| t.map(|i| i + base)));
            }
            let t0 = std::time::Instant::now();
            let rigid = if h == "pack" { pack.clone().into_iter().collect() } else { Vec::new() };
            let (px, n) = points(pos, tri, rigid, hair, 1);
            println!("{h:8} {n} points in {:.1} s", t0.elapsed().as_secs_f32());
            std::fs::write(format!("{dir}/out_{h}.pts"), px.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
        }
    }

    /// The game's models face +y; on the panels they face you, their left hand on your right.
    #[test]
    fn the_body_faces_you() {
        // A slab of a body with a nose at +y and one long arm on the character's right (+x).
        let tetra = |c: [f32; 3], s: [f32; 3]| [[c[0] - s[0], c[1] - s[1], c[2] - s[2]], [c[0] + s[0], c[1] - s[1], c[2] - s[2]], [c[0], c[1] + s[1], c[2] - s[2]], [c[0], c[1], c[2] + s[2]]];
        let (mut pos, mut tri) = (Vec::new(), Vec::new());
        for (c, s) in [([0.0, 0.0, 0.9], [0.1, 0.08, 0.9]), ([0.0, 0.4, 1.7], [0.05, 0.1, 0.03]), ([0.45, 0.0, 1.2], [0.1, 0.03, 0.03]), ([-0.3, 0.0, 1.2], [0.05, 0.03, 0.03])] {
            let b = pos.len() as u32;
            pos.extend(tetra(c, s));
            tri.extend([[b, b + 1, b + 2], [b, b + 1, b + 3], [b + 1, b + 2, b + 3], [b, b + 2, b + 3]]);
        }
        let (px, n) = points(pos, tri, Vec::new(), Vec::new(), 1);
        let at = |row: usize, i: usize| px[row * n + i] as i16;
        let some = |part: u16| (0..n).filter(|&i| px[5 * n + i] == part).collect::<Vec<_>>();
        assert!(some(1).iter().any(|&i| at(1, i) < -1000) && !some(1).iter().any(|&i| at(1, i) > 1000), "the nose is towards you (-y)");
        let (left, right) = (some(3), some(4));
        assert!(!left.is_empty() && !right.is_empty());
        assert!(left.iter().all(|&i| at(0, i) > 0) && right.iter().all(|&i| at(0, i) < 0), "the right arm is on your left");
    }

    #[test]
    fn regions_follow_an_a_pose() {
        // A 1.8 m body from z 0: head, torso, the left arm (x > 0) out to the side, the right leg.
        assert_eq!(region(0.0, 1.7, 0.0, 1.8), 1);
        assert_eq!(region(0.0, 1.2, 0.0, 1.8), 2);
        assert_eq!(region(0.4, 1.2, 0.0, 1.8), 3);
        assert_eq!(region(-0.4, 1.2, 0.0, 1.8), 4);
        assert_eq!(region(-0.1, 0.4, 0.0, 1.8), 6);
    }

    /// StarScreen started again mid-game: the armour put on before is still on the hologram.
    #[test]
    fn what_was_put_on_before_starscreen_started_counts() {
        let line = |class: &str, port: &str| crate::gamelog::parse_line(&format!("<2026-12-27T02:04:42.242Z> [Notice] <AttachmentReceived> Player[JadeStarwatcher] Attachment[{class}_9, {class}, 9] Status[persistent] Port[{port}] Elapsed[0.1] [Team_CoreGameplayFeatures][Inventory]")).unwrap();
        let join = crate::gamelog::parse_line("<2026-12-27T02:04:04.688Z> [Notice] <Join PU> address[1.2.3.4] port[64351] shard[pub_euw1b_1_160] locationId[1] [Team_GameServices][GIM][Matchmaking]").unwrap();
        let mut w = Worn::default();
        for e in [line("rsi_odyssey_undersuit_01_01_01", "Armor_Undersuit"), line("menu_helmet", "Armor_Helmet"), join, line("outlaw_legacy_medium_armor_core_02_01_01", "Armor_Torso")] {
            w.hear(&e);
        }
        w.settle("");
        assert!(w.ports.is_empty());
        w.settle("jadestarwatcher");
        assert_eq!(w.ports.iter().map(|(p, c)| (p.as_str(), c.as_str())).collect::<Vec<_>>(), [("Armor_Torso", "outlaw_legacy_medium_armor_core_02_01_01")]);
        w.hear(&line("rsi_deckcrew_armor_light_helmet_01_01_10", "Armor_Helmet"));
        w.settle("JadeStarwatcher");
        assert_eq!(w.ports.len(), 2);
    }

    #[test]
    fn the_worn_list_follows_the_log() {
        let mut w = Worn::default();
        let at = |port: &str, class: &str| LogEvent::Attached { actor: "JadeStarwatcher".into(), class: class.into(), id: 0, port: port.into() };
        w.note_log(&at("Armor_Helmet", "rsi_odyssey_undersuit_helmet_01_01_01"), "JadeStarwatcher");
        w.note_log(&at("wep_sidearm", "behr_pistol"), "JadeStarwatcher");
        w.note_log(&at("Armor_Torso", "x"), "SomeoneElse");
        assert_eq!(w.ports.len(), 1);
        assert_eq!(w.rev, 1);
        // Clothes and the backpack count; the helmet taken off (slot emptied, then on the hip) goes.
        w.note_log(&at("Clothing_Torso_1", "slaver_jacket_01"), "JadeStarwatcher");
        w.note_log(&at("backpack", "cds_backpack_01"), "JadeStarwatcher");
        w.note_log(&at("Armor_Helmet", "Default"), "JadeStarwatcher");
        w.note_log(&at("helmethook_attach", "rsi_odyssey_undersuit_helmet_01_01_01"), "JadeStarwatcher");
        assert!(w.ports.contains_key("Clothing_Torso_1") && w.ports.contains_key("backpack"));
        assert!(!w.ports.contains_key("Armor_Helmet") && !w.ports.contains_key("helmethook_attach"));
    }
}
