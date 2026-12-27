//! Your character's own face, from the game's files on this PC.
//!
//! The game builds a face by mixing its preset heads: each of 13 regions (a brow, the nose, the
//! jaw…) is a blend of up to four of them. The mix is in the character file you saved
//! (user/client/0/customcharacters/*.chf); the heads are in the head model's .dna in Data.p4k: where
//! each head has its face bones, and how the skin hangs on them. This does the same sum: the bones
//! moved to the mix, the skin following.
//! Nothing of it leaves this PC but the hologram's points and the portrait, to your own panels.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

use crate::scfiles::{qmul, qnorm, qrot, Q, V3};

pub const REGIONS: usize = 13;

/// A character's mix: for each region, up to four (head, share).
pub type Mix = [[(u8, f32); 4]; REGIONS];

/// A saved character, unpacked.
#[derive(Clone, Debug)]
pub struct Saved {
    pub path: PathBuf,
    pub at: std::time::SystemTime,
    pub data: Vec<u8>,
}

/// The contents of a character file: 16 bytes, then zstd (and padding after it).
pub fn unpack(b: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    ruzstd::decoding::StreamingDecoder::new(b.get(16..)?).ok()?.take(1 << 20).read_to_end(&mut out).ok()?;
    Some(out)
}

/// The face's mix in an unpacked character file.
pub fn mix(d: &[u8]) -> Option<Mix> {
    // What comes before the 52 (weight u16, head u8, 0): 13 regions, four a region.
    const MARK: [u8; 4] = [0x0D, 0, 4, 0];
    let at = d.windows(4).skip(0x30).take(0x60).position(|w| w == MARK)? + 0x30 + 8;
    let mut m: Mix = [[(0, 0.0); 4]; REGIONS];
    for k in 0..4 * REGIONS {
        let e = d.get(at + k * 4..at + k * 4 + 4)?;
        m[k % REGIONS][k / REGIONS] = (e[2], f32::from(u16::from_le_bytes([e[0], e[1]])) / 65535.0);
    }
    // Each region's shares make a whole: else this isn't where the mix is.
    m.iter().all(|r| (r.iter().map(|x| x.1).sum::<f32>() - 1.0).abs() < 0.02).then_some(m)
}

/// Every character saved in the channels' customcharacters folders.
pub fn saved(channel_dirs: &[PathBuf]) -> Vec<Saved> {
    let mut out = Vec::new();
    for d in channel_dirs {
        let dir = d.join("user").join("client").join("0").join("customcharacters");
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = e.path();
            if !path.extension().is_some_and(|x| x.eq_ignore_ascii_case("chf")) {
                continue;
            }
            let Ok(at) = e.metadata().and_then(|m| m.modified()) else { continue };
            if let Some(data) = std::fs::read(&path).ok().and_then(|b| unpack(&b)) {
                out.push(Saved { path, at, data });
            }
        }
    }
    out
}

/// A record's id (32 hex digits) as the bytes the game's files have.
pub fn id_bytes(id: &str) -> Option<[u8; 16]> {
    let mut b = [0u8; 16];
    for (i, x) in b.iter_mut().enumerate() {
        *x = u8::from_str_radix(id.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    (id.len() == 32).then_some(b)
}

/// Which saved character you're playing: the one with the hair, brows and beard the log says you
/// have on (`ids`), the newest of those; without a match, simply the newest.
pub fn pick<'a>(saved: impl Iterator<Item = &'a Saved>, ids: &[[u8; 16]]) -> Option<&'a Saved> {
    saved
        .filter(|s| mix(&s.data).is_some())
        .max_by_key(|s| (ids.iter().filter(|id| s.data.windows(16).any(|w| w == id.as_slice())).count(), s.at))
}

struct Bone {
    crc: u32,
    parent: i32,
    q: Q,
    p: V3,
}

fn u16_at(b: &[u8], o: usize) -> usize {
    b.get(o..o + 2).map_or(0, |x| u16::from_le_bytes([x[0], x[1]]) as usize)
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map_or(0, |x| u32::from_le_bytes(x.try_into().unwrap()))
}
fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_bits(u32_at(b, o))
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn dist2(a: V3, b: V3) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum()
}

/// The bones a head's .skin is hung on: name's CRC-32, parent, and place within the parent.
fn skeleton(skin: &[u8]) -> Result<Vec<Bone>> {
    let at = crate::scfiles::chunk(skin, 0xC201_1111)?;
    let n = u32_at(skin, at) as usize;
    if n == 0 || n > 2000 || at + 4 + n * 68 > skin.len() {
        bail!("no skeleton");
    }
    let bones: Vec<Bone> = (0..n)
        .map(|i| {
            let o = at + 4 + i * 68;
            let f = |k: usize| f32_at(skin, o + 12 + k * 4);
            Bone { crc: u32_at(skin, o), parent: u32_at(skin, o + 8) as i32, q: qnorm([f(0), f(1), f(2), f(3)]), p: [f(4), f(5), f(6)] }
        })
        .collect();
    if bones.iter().enumerate().any(|(i, b)| b.parent >= i as i32) {
        bail!("the skeleton isn't in order");
    }
    Ok(bones)
}

/// Where each bone ends up, its parents first.
fn chain(bones: &[Bone], local: &[V3]) -> Vec<V3> {
    let mut w: Vec<(Q, V3)> = Vec::with_capacity(bones.len());
    for (b, p) in bones.iter().zip(local) {
        w.push(match usize::try_from(b.parent).ok().map(|i| w[i]) {
            Some((q, o)) => (qmul(q, b.q), add(o, qrot(q, *p))),
            None => (b.q, *p),
        });
    }
    w.into_iter().map(|x| x.1).collect()
}

/// A face: how far each corner of the head model moves to become it.
#[derive(Clone, Debug, Default)]
pub struct Face {
    base: Vec<V3>,
    moved: Vec<V3>,
}

impl Face {
    /// `dna` and `skin`: the head model's files; `base`: its corners as modelled.
    pub fn new(dna: &[u8], skin: &[u8], base: &[V3], mix: &Mix) -> Result<Face> {
        if !dna.starts_with(b"DNA ") || dna.get(0x28..0x2A) != Some(&[13, 13]) {
            bail!("not a head's DNA");
        }
        let (heads, nb, nj, nv) = (u16_at(dna, 0x2A), u16_at(dna, 0x2C), u16_at(dna, 0x2E), u16_at(dna, 0x30));
        let sec = |k: usize, len: usize| -> Result<usize> {
            let o = u32_at(dna, 0x38 + k * 8) as usize;
            if o < 0x38 || o + len > dna.len() {
                bail!("the DNA is cut short");
            }
            Ok(o)
        };
        let bones = skeleton(skin)?;
        if nv != base.len() || nb != bones.len() || heads == 0 {
            bail!("the DNA is another head's: {nv} corners for {}, {nb} bones for {}", base.len(), bones.len());
        }
        let (names, spots) = (sec(15, nj * 4)?, sec(16, heads * nj * 12)?);
        let (hang, jreg, vreg) = (sec(18, nv * (heads + 1) * 8)?, sec(22, nj * REGIONS * 4)?, sec(23, nv * REGIONS * 4)?);
        if mix.iter().flatten().any(|(h, w)| *w > 0.0 && *h as usize >= heads) {
            bail!("a head that isn't in the DNA");
        }
        let was: Vec<V3> = chain(&bones, &bones.iter().map(|b| b.p).collect::<Vec<_>>());
        // Which bone each joint is, and the regions it follows.
        let bone: Vec<Option<usize>> = (0..nj).map(|j| bones.iter().position(|b| b.crc == u32_at(dna, names + j * 4))).collect();
        let follows: Vec<[f32; REGIONS]> = (0..nj).map(|j| std::array::from_fn(|r| f32_at(dna, jreg + (j * REGIONS + r) * 4))).collect();
        let spot = |h: usize, j: usize| -> V3 { [0, 1, 2].map(|k| f32_at(dna, spots + ((h * nj + j) * 3 + k) * 4)) };
        let mut local: Vec<V3> = bones.iter().map(|b| b.p).collect();
        for j in 0..nj {
            let Some(b) = bone[j] else { continue };
            let mut p = [0.0f32; 3];
            let mut whole = 0.0;
            for (r, w) in follows[j].iter().enumerate() {
                for (h, share) in &mix[r] {
                    let s = spot(*h as usize, j);
                    p = [0, 1, 2].map(|k| p[k] + w * share * s[k]);
                    whole += w * share;
                }
            }
            // A joint of no region (the neck's root) stays as it is.
            let rest = spot(0, j);
            local[b] = [0, 1, 2].map(|k| p[k] + (1.0 - whole) * rest[k]);
        }
        let now = chain(&bones, &local);
        let shift: Vec<V3> = now.iter().zip(&was).map(|(n, w)| [n[0] - w[0], n[1] - w[1], n[2] - w[2]]).collect();
        let moved = (0..nv)
            .map(|v| {
                let o = hang + v * (heads + 1) * 8;
                let mut m = [0.0f32; 3];
                let mut whole = 0.0;
                for (r, shares) in mix.iter().enumerate() {
                    let w = f32_at(dna, vreg + (r * nv + v) * 4);
                    if w == 0.0 {
                        continue;
                    }
                    for (h, share) in shares {
                        for i in 0..8 {
                            let x = w * share * f32::from(dna[o + (*h as usize + 1) * 8 + i]);
                            if x > 0.0 {
                                if let Some(s) = shift.get(dna[o + i] as usize) {
                                    m = [0, 1, 2].map(|k| m[k] + x * s[k]);
                                    whole += x;
                                }
                            }
                        }
                    }
                }
                if whole > 0.0 { m.map(|x| x / whole) } else { m }
            })
            .collect::<Vec<V3>>();
        // A face is a face: centimetres at most. More means the file's layout isn't as it was.
        if moved.iter().flatten().any(|x| !x.is_finite() || x.abs() > 0.06) {
            bail!("the DNA doesn't read as a face");
        }
        Ok(Face { base: base.to_vec(), moved })
    }

    pub fn shape(&self, pos: &mut [V3]) {
        for (p, m) in pos.iter_mut().zip(&self.moved) {
            *p = add(*p, *m);
        }
    }

    /// Hair, brows, eyes, a beard or glasses: they go along with the skin nearest to them.
    pub fn carry(&self, pos: &mut [V3]) {
        const CELL: f32 = 0.02;
        let key = |p: V3| p.map(|x| (x / CELL).floor() as i32);
        let mut grid: std::collections::HashMap<[i32; 3], Vec<usize>> = std::collections::HashMap::new();
        for (i, b) in self.base.iter().enumerate() {
            grid.entry(key(*b)).or_default().push(i);
        }
        // Far from any skin (the ends of long hair): as the skull does on the whole.
        let n = self.moved.len().max(1) as f32;
        let mean = self.moved.iter().fold([0.0f32; 3], |a, m| add(a, m.map(|x| x / n)));
        for p in pos {
            let c = key(*p);
            let (mut sum, mut whole) = (mean.map(|x| x * 1e-3), 1e-3f32);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        for &i in grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]).into_iter().flatten() {
                            let d2 = dist2(self.base[i], *p) / (CELL * CELL);
                            if d2 < 1.0 {
                                let w = (1.0 - d2).powi(3) / (d2 + 0.01);
                                sum = add(sum, self.moved[i].map(|x| x * w));
                                whole += w;
                            }
                        }
                    }
                }
            }
            *p = add(*p, sum.map(|x| x / whole));
        }
    }
}

/// The .dna beside a head's .skin.
pub fn dna_path(skin: &str) -> String {
    Path::new(skin).with_extension("dna").to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A character file's contents with every region from one head, half each of two in the jaw.
    fn character(head: u8, ids: &[[u8; 16]]) -> Vec<u8> {
        let mut d = vec![0u8; 0x40];
        d.extend([0x0D, 0, 4, 0, 4, 0, 0xFF, 0xFF]);
        for k in 0..4 * REGIONS {
            let (r, slot) = (k % REGIONS, k / REGIONS);
            let w: u16 = match (r, slot) { (10, 0) => 32768, (10, 1) => 32767, (_, 0) => 65535, _ => 0 };
            d.extend(w.to_le_bytes());
            d.extend([if slot == 1 { 0 } else { head }, 0]);
        }
        ids.iter().for_each(|i| d.extend(i));
        d
    }

    #[test]
    fn the_mix_is_read_and_the_right_character_picked() {
        let m = mix(&character(1, &[])).unwrap();
        assert_eq!(m[0][0], (1, 1.0));
        assert!((m[10][0].1 - 0.5).abs() < 1e-3 && m[10][1].0 == 0);
        assert!(mix(&[0; 400]).is_none());
        let at = |s: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        let (hair, brow) = (id_bytes("d447479b471583d33ccce8899ff4d094").unwrap(), [7u8; 16]);
        assert_eq!(hair[..2], [0xD4, 0x47]);
        assert!(id_bytes("d447").is_none());
        let all = [
            Saved { path: "a".into(), at: at(1), data: character(1, &[hair, brow]) },
            Saved { path: "b".into(), at: at(2), data: character(2, &[hair]) },
            Saved { path: "broken".into(), at: at(9), data: vec![0; 300] },
        ];
        assert_eq!(pick(all.iter(), &[hair, brow]).unwrap().path, Path::new("a"));
        assert_eq!(pick(all.iter(), &[hair]).unwrap().path, Path::new("b"));
        assert_eq!(pick(all.iter(), &[]).unwrap().path, Path::new("b"));
    }

    /// Two heads, a root and one joint: head 1 has the joint 2 cm further out.
    #[test]
    fn a_face_follows_its_bones_and_carries_the_hair() {
        let bones = [(11u32, -1i32, [0.0f32, 0.0, 1.5]), (22, 0, [0.0, 0.1, 0.1])];
        let mut skin = b"#ivo".to_vec();
        skin.extend(0u32.to_le_bytes());
        skin.extend(1u32.to_le_bytes());
        skin.extend(16u32.to_le_bytes());
        skin.extend(0xC201_1111u32.to_le_bytes());
        skin.extend(0u32.to_le_bytes());
        skin.extend(32u64.to_le_bytes());
        skin.extend(2u32.to_le_bytes());
        for (crc, parent, p) in bones {
            skin.extend(crc.to_le_bytes());
            skin.extend(0u32.to_le_bytes());
            skin.extend(parent.to_le_bytes());
            for v in [0.0, 0.0, 0.0, 1.0, p[0], p[1], p[2], 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0f32] {
                skin.extend(v.to_le_bytes());
            }
        }
        // Corner 0 hangs on the joint, corner 1 on the root.
        let base = [[0.0, 0.1, 1.6], [0.0, 0.0, 1.5]];
        let mut dna = b"DNA V1.6".to_vec();
        dna.resize(0x28, 0);
        dna.extend([13, 13, 2, 0, 2, 0, 2, 0, 2, 0]);
        dna.resize(0x38 + 30 * 8, 0);
        let mut put = |k: usize, b: Vec<u8>| {
            let at = dna.len() as u64;
            dna[0x38 + k * 8..0x40 + k * 8].copy_from_slice(&at.to_le_bytes());
            dna.extend(b);
        };
        let floats = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        put(15, [11u32, 22].iter().flat_map(|x| x.to_le_bytes()).collect());
        put(16, floats(&[0.0, 0.0, 1.5, 0.0, 0.1, 0.1, 0.0, 0.0, 1.5, 0.0, 0.12, 0.1]));
        let mut hang = Vec::new();
        for bone in [1u8, 0] {
            hang.extend([bone, 0, 0, 0, 0, 0, 0, 0]);
            (0..2).for_each(|_| hang.extend([255u8, 0, 0, 0, 0, 0, 0, 0]));
        }
        put(18, hang);
        let mut joints = [0.0f32; 2 * REGIONS];
        joints[REGIONS + 4] = 1.0;   // the joint is the nose's; the root is of no region
        put(22, floats(&joints));
        let mut corners = [0.0f32; 2 * REGIONS];
        corners[4 * 2] = 1.0;
        corners[4 * 2 + 1] = 1.0;
        put(23, floats(&corners));

        let mix = mix(&character(1, &[])).unwrap();
        let f = Face::new(&dna, &skin, &base, &mix).unwrap();
        let mut v = base.to_vec();
        f.shape(&mut v);
        assert!((v[0][1] - 0.12).abs() < 1e-5 && (v[1][1]).abs() < 1e-6, "{v:?}");
        let mut brow = [[0.0, 0.102, 1.6]];
        f.carry(&mut brow);
        assert!((brow[0][1] - 0.122).abs() < 5e-4, "{brow:?}");
        // Another head's files are refused, not drawn as a mess.
        assert!(Face::new(&dna, &skin, &base[..1], &mix).is_err());
        assert!(Face::new(&dna[..dna.len() - 8], &skin, &base, &mix).is_err());
        assert_eq!(dna_path("Objects/heads/x_head.skin"), "Objects/heads/x_head.dna");
    }
}
