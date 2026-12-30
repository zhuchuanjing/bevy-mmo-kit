//! 离线和运行时使用同一组误差、面数和保边规则。输出始终引用原网格顶点。
pub(super) fn model(
    pos: &[[f32; 3]], original: &[u32], extent: f32, error: f32, compact_crown: bool, far: bool,
) -> Vec<u32> {
    if original.len() < 96 || extent <= 0. {
        return Vec::new();
    }
    let error = error * if far { 2.5 } else { 1. };
    let percent = if compact_crown { [50, 25] } else { [65, 35] }[usize::from(far)];
    let target = original.len() / 3 * percent / 100 * 3;
    let mut out = vec![0; original.len()];
    let n = meshopt_rs::simplify::simplify(&mut out, original, pos, target, error / extent);
    out.truncate(n);
    out
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a * (1. - t) + b * t
}

// 每块四边保留全部采样点，任意相邻档位都共享完整边。扇面偏差过大的区域继续细分。
pub(super) fn ground(pos: &[[f32; 3]], far: bool, compact: bool) -> Vec<u32> {
    let row = pos.iter().take_while(|p| p[0] == pos[0][0]).count();
    if row < 2 || !pos.len().is_multiple_of(row) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let (nx, nz) = (pos.len() / row - 1, row - 1);
    if compact {
        let (step, error) = if far { (8, 1.2) } else { (4, 0.65) };
        if nx.is_multiple_of(step) && nz.is_multiple_of(step) {
            return compact_ground(pos, row, nx, nz, step, error);
        }
    }
    let (width, error) = if far { (8, 0.105) } else { (4, 0.045) };
    for x in (0..nx).step_by(width) {
        for z in (0..nz).step_by(width) {
            let (w, h) = (width.min(nx - x), width.min(nz - z));
            tile(&mut out, pos, row, x * row + z, w, h, error);
        }
    }
    out
}

// 先按高度误差细分，再共同使用每条边上的节点。块外沿保留所有点，切档处也不会开裂。
fn compact_ground(pos: &[[f32; 3]], row: usize, nx: usize, nz: usize, step: usize, error: f32) -> Vec<u32> {
    let index = |x, z| x * row + z;
    let mut corners = vec![false; pos.len()];
    for x in 0..=nx {
        corners[index(x, 0)] = true;
        corners[index(x, nz)] = true;
    }
    for z in 0..=nz {
        corners[index(0, z)] = true;
        corners[index(nx, z)] = true;
    }
    let mut leaves = Vec::new();
    for x in (0..nx).step_by(step) {
        for z in (0..nz).step_by(step) {
            split_ground(pos, row, [x, z, step], error, &mut corners, &mut leaves);
        }
    }

    let mut out = Vec::new();
    let mut ring = Vec::with_capacity(4 * step);
    for [x, z, span] in leaves {
        ring.clear();
        for edge in 0..4 {
            for t in 0..span {
                let i = match edge {
                    0 => index(x + t, z),
                    1 => index(x + span, z + t),
                    2 => index(x + span - t, z + span),
                    _ => index(x, z + span - t),
                };
                if corners[i] {
                    ring.push(i as u32);
                }
            }
        }
        if ring.len() == 4 {
            let [a, b, d, c] = [ring[0], ring[1], ring[2], ring[3]];
            out.extend([a, b, c, b, d, c]);
        } else {
            let mid = index(x + span / 2, z + span / 2) as u32;
            for i in 0..ring.len() {
                out.extend([mid, ring[i], ring[(i + 1) % ring.len()]]);
            }
        }
    }
    out
}

fn split_ground(pos: &[[f32; 3]], row: usize, tile: [usize; 3], error: f32, corners: &mut [bool], leaves: &mut Vec<[usize; 3]>) {
    let [x, z, span] = tile;
    let index = |a, b| (x + a) * row + z + b;
    let a = pos[index(0, 0)][1];
    let b = pos[index(span, 0)][1];
    let c = pos[index(0, span)][1];
    let d = pos[index(span, span)][1];
    let flat = span == 1 || (0..=span).all(|i| {
        (0..=span).all(|j| {
            let u = i as f32 / span as f32;
            let v = j as f32 / span as f32;
            let height = if i + j <= span {
                a + (b - a) * u + (c - a) * v
            } else {
                d + (c - d) * (1. - u) + (b - d) * (1. - v)
            };
            (pos[index(i, j)][1] - height).abs() <= error
        })
    });
    if !flat {
        let half = span / 2;
        for i in [0, half] {
            for j in [0, half] {
                split_ground(pos, row, [x + i, z + j, half], error, corners, leaves);
            }
        }
        return;
    }
    corners[index(0, 0)] = true;
    corners[index(span, 0)] = true;
    corners[index(0, span)] = true;
    corners[index(span, span)] = true;
    leaves.push(tile);
}

fn tile(out: &mut Vec<u32>, pos: &[[f32; 3]], row: usize, base: usize, w: usize, h: usize, error: f32) {
    let id = |x: usize, z: usize| base + x * row + z;
    if w == h && matches!(w, 4 | 8) {
        let c = w / 2;
        let center = id(c, c);
        let perimeter = |i: usize| match (i / w, i % w) {
            (0, t) => id(t, 0),
            (1, t) => id(w, t),
            (2, t) => id(w - t, w),
            (_, t) => id(0, w - t),
        };
        let y = |i: usize| pos[i][1];
        let flat = (1..w).all(|x| {
            (1..w).all(|z| {
                let dx = x as isize - c as isize;
                let dz = z as isize - c as isize;
                let r = dx.abs().max(dz.abs());
                if r == 0 {
                    return true;
                }
                let t = if -dz == r {
                    r + dx
                } else if dx == r {
                    3 * r + dz
                } else if dz == r {
                    5 * r - dx
                } else {
                    7 * r - dz
                };
                let s = t as f32 * c as f32 / r as f32;
                let j = s as usize;
                let edge = lerp(y(perimeter(j)), y(perimeter((j + 1) % (4 * w))), s.fract());
                (lerp(y(center), edge, r as f32 / c as f32) - y(id(x, z))).abs() <= error
            })
        });
        if flat {
            for j in 0..4 * w {
                out.extend([center as u32, perimeter(j) as u32, perimeter((j + 1) % (4 * w)) as u32]);
            }
            return;
        }
        if w == 8 {
            for i in [0, 4] {
                for j in [0, 4] {
                    tile(out, pos, row, id(i, j), 4, 4, error);
                }
            }
            return;
        }
    }
    for x in 0..w {
        for z in 0..h {
            let i = id(x, z) as u32;
            let j = i + row as u32;
            out.extend([i, j, i + 1, j, j + 1, i + 1]);
        }
    }
}
