//! 离线按实际场景三角面生成阻挡。坐标保持 Bevy 的 (X, Y, -Z)。
use std::io::{self, Read, Write};
type V = [f32; 3];
type Tri = [V; 3];
const RADIUS: f32 = 0.30;
const STEP: f32 = 0.35;
const HEAD: f32 = 1.70;
const RISE: f32 = 0.60;

fn extent(t: &Tri, axis: usize, limit: usize, pad: f32) -> std::ops::Range<usize> {
    let a = t.map(|v| if axis == 2 { -v[axis] } else { v[axis] });
    let min = a.into_iter().fold(f32::INFINITY, f32::min);
    let max = a.into_iter().fold(f32::NEG_INFINITY, f32::max);
    (((min - pad) * 2. - 0.5).ceil() as usize).min(limit)..(((max + pad) * 2. + 0.5).floor() as usize).min(limit)
}

fn point(x: usize, z: usize) -> V {
    [x as f32 * 0.5 + 0.25, 0., -(z as f32 * 0.5 + 0.25)]
}
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn cross(a: V, b: V) -> f32 {
    a[0] * b[2] - a[2] * b[0]
}
fn normal([a, b, c]: Tri) -> f32 {
    let u = sub(b, a);
    let v = sub(c, a);
    let y = cross(u, v);
    let x = u[2] * v[1] - u[1] * v[2];
    let z = u[1] * v[0] - u[0] * v[1];
    y / (x * x + y * y + z * z).sqrt()
}

fn elevation([a, b, c]: Tri, p: V) -> Option<f32> {
    let u = sub(b, a);
    let v = sub(c, a);
    let d = sub(p, a);
    let det = cross(u, v);
    let s = cross(d, v) / det;
    let t = cross(u, d) / det;
    (s >= -1e-5 && t >= -1e-5 && s + t <= 1.00001).then(|| a[1] + s * u[1] + t * v[1])
}

// 沿脚底台阶上缘和头顶两平面裁切。投影的边、面都要测，竖墙投影可以退化为线段。
fn clip(input: &[V], out: &mut [V; 6], level: f32, above: bool) -> usize {
    let mut n = 0;
    let mut prev = input[input.len() - 1];
    let inside = |v: V| if above { v[1] >= level } else { v[1] <= level };
    for &p in input {
        if inside(p) != inside(prev) {
            let f = (level - prev[1]) / (p[1] - prev[1]);
            out[n] = std::array::from_fn(|i| prev[i] + f * (p[i] - prev[i]));
            n += 1;
        }
        if inside(p) {
            out[n] = p;
            n += 1;
        }
        prev = p;
    }
    n
}
fn intersects(t: &Tri, p: V, foot: f32) -> bool {
    let low = foot + STEP;
    let high = foot + HEAD;
    if t.iter().all(|v| v[1] <= low) || t.iter().all(|v| v[1] >= high) {
        return false;
    }
    let mut a = [[0.; 3]; 6];
    let mut b = a;
    let n = clip(t, &mut a, low, true);
    if n == 0 {
        return false;
    }
    let n = clip(&a[..n], &mut b, high, false);
    if n == 0 {
        return false;
    }
    let mut prev = b[n - 1];
    let (mut pos, mut neg) = (false, false);
    let mut area = 0.;
    for &q in &b[..n] {
        let v = sub(q, prev);
        let d = sub(p, prev);
        let side = cross(v, d);
        area += side;
        pos |= side > 0.;
        neg |= side < 0.;
        let dot = |u: V, w: V| u[0] * w[0] + u[2] * w[2];
        let f = (dot(d, v) / dot(v, v).max(1e-12)).clamp(0., 1.);
        let x = d[0] - f * v[0];
        let z = d[2] - f * v[2];
        if x * x + z * z <= RADIUS * RADIUS {
            return true;
        }
        prev = q;
    }
    area.abs() > 1e-7 && !(pos && neg)
}

// 栈道连接斜桥时，两格中心的高差含有坡面本身的升降。只在两个真实承重面
// 重叠时沿中心线定位高台边沿，按边沿的实际落差检查，不跨越模型间的空隙。
fn platform_seam(high: Tri, low: Tri, a: V, b: V) -> bool {
    if elevation(high, a).is_none() || elevation(low, b).is_none() || elevation(high, b).is_some() {
        return false;
    }
    let (mut left, mut right) = (a, b);
    for _ in 0..14 {
        let mid = std::array::from_fn(|i| (left[i] + right[i]) * 0.5);
        if elevation(high, mid).is_some() {
            left = mid;
        } else {
            right = mid;
        }
    }
    match (elevation(high, left), elevation(low, left)) {
        (Some(y), Some(z)) => (y - z).abs() <= RISE,
        _ => false,
    }
}

fn bake(
    w: usize,
    h: usize,
    mut floor: Vec<f32>,
    slope: &[u8],
    faces: &[Tri],
    water: &[Tri],
    flood: &[Tri],
    platforms: &[Tri],
    stairs: usize,
    fixed_faces: usize,
    live: bool,
    mut out: impl Write,
) -> io::Result<()> {
    let len = w * h;
    let mut hits = Vec::new();
    let mut deck = vec![u32::MAX; len];
    // 有明确承重模型的悬空关卡，按真实的向上三角面取高。未命中时保留原有地形或空洞。
    for (id, t) in platforms.iter().enumerate() {
        if !(normal(*t) > 0.65) {
            continue;
        }
        for x in extent(t, 0, w, 0.) {
            for z in extent(t, 2, h, 0.) {
                let i = x * h + z;
                if let Some(y) = elevation(*t, point(x, z))
                    && (!floor[i].is_finite() || y > floor[i])
                {
                    floor[i] = y;
                    deck[i] = (faces.len() + id) as u32;
                }
            }
        }
    }
    let neighbors = |i: usize| [i.wrapping_sub(h), i + h, if i % h == 0 { len } else { i - 1 }, if i % h == h - 1 { len } else { i + 1 }];
    for (id, t) in faces[..fixed_faces].iter().enumerate() {
        if !(normal(*t) > 0.65) {
            continue;
        }
        for x in extent(t, 0, w, 0.) {
            for z in extent(t, 2, h, 0.) {
                let i = x * h + z;
                if let Some(y) = elevation(*t, point(x, z))
                    && y > floor[i] + 0.015
                {
                    hits.push((i, y, id as u32));
                }
            }
        }
    }
    // 先从能踏上的地面扩展。孤立屋顶不能吸附到城门下的人物。
    let ground = floor.clone();
    loop {
        let mut changed = false;
        hits.retain(|&(i, y, id)| {
            if y <= floor[i] {
                return false;
            }
            if y <= ground[i] + STEP || neighbors(i).into_iter().any(|j| j < len && (floor[j] - y).abs() <= RISE) {
                floor[i] = y;
                deck[i] = id;
                changed = true;
                false
            } else {
                true
            }
        });
        if !changed {
            break;
        }
    }
    drop(hits);
    // 动态桥面在静态地表已确定后参与取高。相邻边仍按相同的净空与坡度生成。
    for (id, t) in faces.iter().enumerate().skip(fixed_faces) {
        if !(normal(*t) > 0.65) {
            continue;
        }
        for x in extent(t, 0, w, 0.) {
            for z in extent(t, 2, h, 0.) {
                let i = x * h + z;
                if let Some(y) = elevation(*t, point(x, z))
                    && (!floor[i].is_finite() || y > floor[i] + 0.015)
                {
                    floor[i] = y;
                    deck[i] = id as u32;
                }
            }
        }
    }
    let mut open: Vec<_> = floor.iter().enumerate().map(|(i, v)| v.is_finite() && (slope[i] == 0 || deck[i] != u32::MAX)).collect();
    // 城内水面 32.39 米，原表敌人所在的低路面为 31.33124 米，地表量化后为 31.33030 米。
    // 只允许这一水层覆盖的路面涉水，较低的河床仍阻挡。
    for (t, depth) in water.iter().map(|t| (t, STEP)).chain(flood.iter().map(|t| (t, 1.06))) {
        for x in extent(t, 0, w, 0.) {
            for z in extent(t, 2, h, 0.) {
                let i = x * h + z;
                if elevation(*t, point(x, z)).is_some_and(|water| water > floor[i] + depth) {
                    open[i] = false;
                }
            }
        }
    }
    let mut walls = Vec::new();
    for (id, t) in faces.iter().enumerate() {
        let mut contact = false;
        for x in extent(t, 0, w, RADIUS) {
            for z in extent(t, 2, h, RADIUS) {
                let i = x * h + z;
                if !floor[i].is_finite() || (!open[i] && (!live || contact)) {
                    continue;
                }
                if intersects(t, point(x, z), floor[i]) {
                    open[i] = false;
                    contact = true;
                }
            }
        }
        if live && contact && normal(*t).abs() < 0.65 {
            walls.push(id);
        }
    }
    let mut flags = vec![0u8; len];
    for i in 0..len {
        if !open[i] {
            continue;
        }
        flags[i] = 3;
        for (dir, j) in neighbors(i).into_iter().enumerate() {
            if j >= len || !open[j] {
                continue;
            }
            // 单独标出的台阶按厘米精度比较。普通地表、高台和墙沿保持原始浮点落差。
            let stair = |k: usize| deck[k] != u32::MAX && deck[k] as usize >= faces.len() + stairs;
            let diff = (floor[i] - floor[j]).abs();
            let rise = if stair(i) && stair(j) { (diff * 100.).round() / 100. } else { diff };
            if rise > RISE {
                let (a, b) = if floor[i] > floor[j] { (i, j) } else { (j, i) };
                let surface = |k: usize| platforms.get((deck[k] as usize).wrapping_sub(faces.len()));
                let (Some(high), Some(low)) = (surface(a), surface(b)) else { continue };
                if !platform_seam(*high, *low, point(a / h, a % h), point(b / h, b % h)) {
                    continue;
                }
            }
            flags[i] |= [32, 16, 128, 64][dir];
            if dir == 1 {
                flags[i] |= 4
            }
            if dir == 3 {
                flags[i] |= 8
            }
        }
    }
    out.write_all(&flags)?;
    let count = if live { walls.len() as u32 } else { 0 };
    out.write_all(&count.to_le_bytes())?;
    let write_face = |out: &mut dyn Write, t: Tri| -> io::Result<()> {
        for v in t.into_iter().flatten() {
            out.write_all(&v.to_le_bytes())?;
        }
        Ok(())
    };
    for id in walls {
        write_face(&mut out, faces[id])?;
    }
    if live {
        for (i, id) in deck.into_iter().enumerate() {
            if id != u32::MAX && open[i] {
                out.write_all(&(i as u32).to_le_bytes())?;
                out.write_all(&floor[i].to_le_bytes())?;
                let j = id as usize;
                write_face(&mut out, if j < faces.len() { faces[j] } else { platforms[j - faces.len()] })?;
            }
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let mut input = io::BufReader::new(io::stdin().lock());
    let mut word = || -> io::Result<[u8; 4]> {
        let mut b = [0; 4];
        input.read_exact(&mut b)?;
        Ok(b)
    };
    let w = u32::from_le_bytes(word()?) as usize;
    let h = u32::from_le_bytes(word()?) as usize;
    let live = u32::from_le_bytes(word()?) != 0;
    assert!(w > 0 && h > 0 && w <= 8192 && h <= 8192, "地形尺寸无效");
    let floor = (0..w * h).map(|_| word().map(f32::from_le_bytes)).collect::<Result<Vec<_>, _>>()?;
    let mut slope = vec![0; w * h];
    input.read_exact(&mut slope)?;
    let mut word = || -> io::Result<[u8; 4]> {
        let mut b = [0; 4];
        input.read_exact(&mut b)?;
        Ok(b)
    };
    let mut steps = Vec::new();
    let mut flood = Vec::new();
    let mut bridges = Vec::new();
    let (mut faces, mut water, mut platforms) = (Vec::new(), Vec::new(), Vec::new());
    loop {
        let count = u32::from_le_bytes(word()?);
        if count == 0 {
            break;
        }
        let dest = match u32::from_le_bytes(word()?) {
            0 => &mut faces,
            1 => &mut water,
            2 => &mut platforms,
            3 => &mut flood,
            4 => &mut steps,
            5 => &mut bridges,
            value => panic!("未知模型类别 {value}"),
        };
        for _ in 0..count {
            let mut t = [[0.; 3]; 3];
            for v in t.iter_mut().flatten() {
                *v = f32::from_le_bytes(word()?);
                assert!(v.is_finite(), "模型顶点不是有限值");
            }
            dest.push(t);
        }
    }
    let stairs = platforms.len();
    platforms.extend(steps);
    let fixed_faces = faces.len();
    faces.extend(bridges);
    bake(w, h, floor, &slope, &faces, &water, &flood, &platforms, stairs, fixed_faces, live, io::BufWriter::new(io::stdout().lock()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramp_must_meet_platform_and_respect_rise() {
        let platform = [[0., 1., -1.], [0.4, 1., -1.], [0.4, 1., 1.]];
        let slope = [[0., 0.68, -1.], [1., 0.08, -1.], [0.5, 0.38, 1.]];
        let a = [0.25, 0., 0.];
        let b = [0.75, 0., 0.];
        assert!(platform_seam(platform, slope, a, b));
        assert!(!platform_seam(platform, slope.map(|[x, y, z]| [x, y - 0.1, z]), a, b));
        assert!(!platform_seam(platform, slope.map(|[x, y, z]| [x + 0.25, y, z]), a, b));
    }

    #[test]
    fn flood_is_local_and_deep_water_still_blocks() {
        let plane = [[[0., 32.39, 0.], [0., 32.39, -4.], [4., 32.39, 0.]]];
        let mask = |water: &[Tri], flood: &[Tri]| {
            let mut out = Vec::new();
            bake(2, 2, vec![31.3303, 30., 32.5, f32::NAN], &[0; 4], &[], water, flood, &[], 0, 0, false, &mut out).unwrap();
            out[..4].iter().map(|v| v & 1).collect::<Vec<_>>()
        };
        assert_eq!(mask(&plane, &[]), [0, 0, 1, 0]);
        assert_eq!(mask(&[], &plane), [1, 0, 1, 0]);
    }
}
