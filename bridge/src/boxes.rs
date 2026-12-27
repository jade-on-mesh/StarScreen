//! Cargo boxes: how a load splits into the sizes a terminal sells, so that it really goes into your
//! ship's grids (their sizes, and the largest box each takes, are from the game's own files).

/// One cargo grid, in SCU cells (1.25 m): width, length, height; then the largest box it takes.
pub type Grid = [u8; 6];

/// The game's boxes: SCU, and width, length and height in cells.
const BOXES: [(u32, [usize; 3]); 7] = [(32, [2, 8, 2]), (24, [2, 6, 2]), (16, [2, 4, 2]), (8, [2, 2, 2]), (4, [2, 2, 1]), (2, [1, 2, 1]), (1, [1, 1, 1])];

/// "8,16,24,32" as UEX writes it, largest first; nothing said: every size.
pub fn sizes(s: &str) -> Vec<u32> {
    let v: Vec<u32> = BOXES.iter().map(|b| b.0).filter(|n| s.split(',').any(|x| x.trim().parse() == Ok(*n))).collect();
    if v.is_empty() { BOXES.iter().map(|b| b.0).collect() } else { v }
}

/// How a box can stand in a grid (turned or not), if the grid takes it at all.
fn stands(g: &Grid, d: [usize; 3]) -> Vec<[usize; 3]> {
    let turned = [d[1], d[0], d[2]];
    let mut v = vec![d];
    if turned != d {
        v.push(turned);
    }
    // The game's limit is on the box's two sides whichever way it's turned, and its height.
    let (a, b) = (g[3].min(g[4]) as usize, g[3].max(g[4]) as usize);
    v.retain(|t| t[0] <= g[0] as usize && t[1] <= g[1] as usize && t[2] <= g[2] as usize && t[2] <= g[5] as usize && d[0].min(d[1]) <= a && d[0].max(d[1]) <= b);
    v
}

/// The largest box a ship takes; 32 when its grids aren't known.
pub fn largest(grids: &[Grid]) -> u32 {
    if grids.is_empty() {
        return 32;
    }
    BOXES.iter().find(|(_, d)| grids.iter().any(|g| !stands(g, *d).is_empty())).map_or(1, |b| b.0)
}

pub fn volume(grids: &[Grid]) -> u32 {
    grids.iter().map(|g| u32::from(g[0]) * u32::from(g[1]) * u32::from(g[2])).sum()
}

struct Hold {
    g: Grid,
    full: Vec<bool>,
}

impl Hold {
    fn at(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.g[1] as usize + y) * self.g[0] as usize + x
    }
    /// Puts a box in, on the floor or on what's under it; false if there's no room.
    fn put(&mut self, d: [usize; 3]) -> bool {
        let (w, l, h) = (self.g[0] as usize, self.g[1] as usize, self.g[2] as usize);
        for t in stands(&self.g, d) {
            for z in 0..=h - t[2] {
                for y in 0..=l - t[1] {
                    'spot: for x in 0..=w - t[0] {
                        for k in 0..t[2] {
                            for j in 0..t[1] {
                                for i in 0..t[0] {
                                    if self.full[self.at(x + i, y + j, z + k)] || (k == 0 && z > 0 && !self.full[self.at(x + i, y + j, z - 1)]) {
                                        continue 'spot;
                                    }
                                }
                            }
                        }
                        for k in 0..t[2] {
                            for j in 0..t[1] {
                                for i in 0..t[0] {
                                    let n = self.at(x + i, y + j, z + k);
                                    self.full[n] = true;
                                }
                            }
                        }
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// Splits loads into boxes that go in: for each load (its SCU, the sizes it comes in, largest first)
/// the boxes as (size, how many). What doesn't fit is left out, so a sum can be less than asked.
pub fn pack(grids: &[Grid], loads: &[(u32, Vec<u32>)]) -> Vec<Vec<(u32, u32)>> {
    if grids.is_empty() {
        // Grids not known: just the fewest boxes.
        return loads
            .iter()
            .map(|(scu, sizes)| {
                let mut left = *scu;
                sizes.iter().filter_map(|s| { let n = left / s; left -= n * s; (n > 0).then_some((*s, n)) }).collect()
            })
            .collect();
    }
    let mut holds: Vec<Hold> = grids.iter().map(|g| Hold { g: *g, full: vec![false; g[0] as usize * g[1] as usize * g[2] as usize] }).collect();
    holds.sort_by_key(|h| std::cmp::Reverse(h.full.len()));
    let mut left: Vec<u32> = loads.iter().map(|l| l.0).collect();
    let mut out: Vec<Vec<(u32, u32)>> = vec![Vec::new(); loads.len()];
    // Big boxes first, whichever load they're for: they're the hard ones to place.
    for (size, d) in BOXES {
        for (i, (_, sizes)) in loads.iter().enumerate() {
            if !sizes.contains(&size) {
                continue;
            }
            let mut n = 0;
            while left[i] >= size && holds.iter_mut().any(|h| h.put(d)) {
                left[i] -= size;
                n += 1;
            }
            if n > 0 {
                out[i].push((size, n));
            }
        }
    }
    out
}

/// "3×32, 1×16".
pub fn say(b: &[(u32, u32)]) -> String {
    b.iter().map(|(s, n)| format!("{n}×{s}")).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    // As the game's files have them: MISC Hull A (four of these), Drake Cutlass Black, RSI Zeus CL.
    const HULL_A: Grid = [2, 4, 2, 2, 4, 2];
    const CUTLASS: [Grid; 2] = [[1, 3, 2, 1, 1, 1], [4, 5, 2, 4, 5, 2]];

    #[test]
    fn boxes_go_into_real_grids() {
        let a = [HULL_A; 4];
        assert_eq!((volume(&a), largest(&a)), (64, 16));
        assert_eq!(pack(&a, &[(64, sizes(""))]), vec![vec![(16, 4)]]);
        // Only 32s sold: none go in a Hull A.
        assert_eq!(pack(&a, &[(64, vec![32])]), vec![vec![]]);
        assert_eq!((volume(&CUTLASS), largest(&CUTLASS)), (46, 16));
        let p = pack(&CUTLASS, &[(46, sizes("1,2,4,8,16"))]);
        assert_eq!(p[0].iter().map(|(s, n)| s * n).sum::<u32>(), 46, "{p:?}");
        // Two loads share the hold.
        let two = pack(&CUTLASS, &[(32, sizes("8,16")), (14, sizes("1,2,4"))]);
        assert_eq!(two[0], vec![(16, 2)]);
        assert_eq!(two[1].iter().map(|(s, n)| s * n).sum::<u32>(), 14, "{two:?}");
        assert_eq!(say(&[(32, 3), (16, 1)]), "3×32, 1×16");
        assert_eq!(pack(&[], &[(100, sizes("8,16,24,32"))]), vec![vec![(32, 3)]]);
    }
}
