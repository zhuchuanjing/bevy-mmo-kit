//! 两端共用半米格。低两位为玩家、NPC 通行，随后是正 X/Z 高差和四个有向门户。
use std::{cell::RefCell, cmp::Reverse, collections::BinaryHeap};

type Point = [f32; 2];

// 复用搜索内存。每次只清理本次入堆的格子，线程之间不共享路径或地图状态。
#[derive(Default)]
struct Search {
    nodes: Vec<(u32, u32)>,
    touched: Vec<usize>,
    queue: BinaryHeap<Reverse<(usize, usize, usize)>>,
}
thread_local! { static SEARCH: RefCell<Search> = RefCell::default(); }

#[derive(Clone, Copy)]
pub struct Grid<'a> {
    cells: &'a [u8],
    stride: usize,
    mesh: bool,
}

impl<'a> Grid<'a> {
    pub fn read(raw: &'a [u8], map: i32, width: usize, height: usize, mesh: bool) -> Option<Self> {
        let header = raw.get(..8)?;
        let w = u16::from_le_bytes([header[4], header[5]]) as usize;
        let h = u16::from_le_bytes([header[6], header[7]]) as usize;
        if i32::from_le_bytes(header[..4].try_into().ok()?) != map || (w, h) != (width, height) || w == 0 || h == 0 || w > 4096 || h > 4096 || raw.len() != 8 + 4 * w * h {
            return None;
        }
        Some(Self { cells: &raw[8..], stride: h * 2, mesh })
    }

    fn index(&self, [x, z]: Point) -> Option<usize> {
        if !(x >= 0. && z >= 0. && x * 2. < (self.cells.len() / self.stride) as f32 && z * 2. < self.stride as f32) {
            return None;
        }
        Some((x * 2.) as usize * self.stride + (z * 2.) as usize)
    }
    fn center(&self, i: usize) -> Point {
        [(i / self.stride) as f32 * 0.5 + 0.25, (i % self.stride) as f32 * 0.5 + 0.25]
    }
    fn open(&self, i: usize) -> bool {
        self.cells[i] & (1 << self.mesh as u8) != 0
    }

    fn edge(&self, i: usize, j: usize) -> bool {
        let z = i.abs_diff(j) == 1;
        self.open(j) && self.cells[i.min(j)] & (4 << z as u8) != 0 && (!self.mesh || self.cells[i] & (16 << (2 * z as u8 + (j < i) as u8)) != 0)
    }
    fn diagonal(&self, i: usize, x: usize, z: usize, j: usize) -> bool {
        self.edge(i, x) && self.edge(i, z) && self.edge(x, j) && self.edge(z, j)
    }

    // 经典版点击落点修正只考虑从角色实际位置可到达的区域。对角移动也要求两条正交边可通。
    pub fn reachable(&self, a: Point) -> Vec<bool> {
        let mut seen = vec![false; self.cells.len()];
        let Some(start) = self.index(a).filter(|&i| self.open(i)) else { return seen };
        let mut queue = vec![start];
        seen[start] = true;
        while let Some(i) = queue.pop() {
            for j in [i.wrapping_sub(1), i + 1, i.wrapping_sub(self.stride), i + self.stride] {
                if j < seen.len() && !seen[j] && (i.abs_diff(j) > 1 || i / self.stride == j / self.stride) && self.edge(i, j) {
                    seen[j] = true;
                    queue.push(j);
                }
            }
        }
        seen
    }

    // 依次穿过每条网格边。正好经过角时，两种正交顺序都必须合法。
    pub fn clear(&self, a: Point, b: Point) -> bool {
        self.trace::<false>(a, b, 0.)
    }

    // 分包和逐帧移动都会舍入。靠墙角过近时保留路径上的原拐点，实际通行格仍按 clear 判定。
    pub fn route_clear(&self, a: Point, b: Point, corner_clearance: f64) -> bool {
        self.trace::<true>(a, b, corner_clearance)
    }

    fn trace<const SMOOTH: bool>(&self, a: Point, b: Point, corner_clearance: f64) -> bool {
        let (Some(mut i), Some(end)) = (self.index(a), self.index(b)) else { return false };
        if !self.open(i) || !self.open(end) {
            return false;
        }
        if i == end {
            return true;
        }
        let sx = if b[0] > a[0] { self.stride as isize } else { -(self.stride as isize) };
        let sz = if b[1] > a[1] { 1 } else { -1 };
        let dx = (b[0] as f64 - a[0] as f64).abs();
        let dz = (b[1] as f64 - a[1] as f64).abs();
        let mut x = ((i / self.stride + usize::from(sx > 0)) as f64 - 2. * a[0] as f64).abs();
        let mut z = ((i % self.stride + usize::from(sz > 0)) as f64 - 2. * a[1] as f64).abs();
        // x、z 按半米格计，dx、dz 按米计。用端点各轴一个浮点间距界定误差。
        let spacing = |k: usize| {
            let v = a[k].max(b[k]);
            (v.next_up() - v) as f64
        };
        let tolerance = if SMOOTH { 2. * ((spacing(0) + corner_clearance) * dz + (spacing(1) + corner_clearance) * dx) } else { 0. };
        while i != end {
            let cross_x = i / self.stride != end / self.stride;
            let cross_z = i % self.stride != end % self.stride;
            let step_x = cross_x && (!cross_z || x * dz <= z * dx);
            let step_z = cross_z && (!cross_x || z * dx <= x * dz);
            if SMOOTH && cross_x && cross_z && step_x != step_z && (x * dz - z * dx).abs() <= tolerance {
                let ix = i.wrapping_add_signed(sx);
                let iz = i.wrapping_add_signed(sz);
                if !self.diagonal(i, ix, iz, ix.wrapping_add_signed(sz)) {
                    return false;
                }
            }
            let mut j = i;
            if step_x {
                j = j.wrapping_add_signed(sx);
                x += 1.;
            }
            if step_z {
                j = j.wrapping_add_signed(sz);
                z += 1.;
            }
            if step_x && step_z {
                if !self.diagonal(i, i.wrapping_add_signed(sx), i.wrapping_add_signed(sz), j) {
                    return false;
                }
            } else if !self.edge(i, j) {
                return false;
            }
            i = j;
        }
        true
    }

    // 萌战神 r5494 Map.InitRaysMask / GetNPCMovePos。仅用于 NPC 巡逻、逃跑，
    // 方向由半米格的整数差决定，不能把格内小数带进原版采样。
    pub(super) fn npc_ray(&self, a: Point, mut b: Point) -> Option<(Point, bool)> {
        let start = self.index(a)?;
        if !self.open(start) || !b.iter().all(|v| v.is_finite()) {
            return None;
        }
        for (v, n) in b.iter_mut().zip([self.cells.len() / self.stride, self.stride]) {
            if *v < 0. {
                *v = 0.;
            } else if *v >= n as f32 * 0.5 {
                *v = (n - 1) as f32 * 0.5;
            }
        }
        let end = self.index(b)?;
        let x = (end / self.stride) as i32 - (start / self.stride) as i32;
        let z = (end % self.stride) as i32 - (start % self.stride) as i32;
        // 原版 MSD = MAX_SKILL_DISTANCE * 2。超出查表范围也要在调用处复查直线。
        // 当前运行格没有旧 mesh_id。实际线段允许直达时保留原目标，
        // 只有受阻才查询原格步进，不能让格内偏移导致可直达目标被截短。
        if self.clear(a, b) || !(-60..60).contains(&x) || !(-60..60).contains(&z) {
            return Some((b, false));
        }
        let count = ((x * x + z * z) as f32).sqrt() / 0.1;
        let (dx, dz) = (x as f32 / count, z as f32 / count);
        let (mut u, mut v) = (0f32, 0f32);
        let mut i = start;
        for _ in 0..=count as i32 {
            u += dx;
            v += dz;
            // C# sbyte 转换向零截断，负方向不能用 floor。
            let j = start.wrapping_add_signed((u as isize) * self.stride as isize + v as isize);
            if i == j {
                continue;
            }
            let legal = if i / self.stride != j / self.stride && i % self.stride != j % self.stride {
                self.diagonal(i, j / self.stride * self.stride + i % self.stride,
                              i / self.stride * self.stride + j % self.stride, j)
            } else {
                self.edge(i, j)
            };
            if !legal {
                return Some(([(i / self.stride) as f32 * 0.5, (i % self.stride) as f32 * 0.5], true));
            }
            i = j;
        }
        Some((b, false))
    }

    // 路径倒序，末尾是下一拐点。只为访问过的格子分配父节点，直线移动不建堆。
    pub fn route(&self, a: Point, b: Point, range: f32) -> Vec<Point> {
        self.route_with_clearance(a, b, range, 0.)
    }

    pub fn route_with_clearance(&self, a: Point, b: Point, range: f32, corner_clearance: f64) -> Vec<Point> {
        let (Some(start), Some(goal)) = (self.index(a), self.index(b)) else { return vec![] };
        if !self.open(start) || !range.is_finite() || range < 0. {
            return vec![];
        }
        if self.route_clear(a, b, corner_clearance) {
            return vec![b];
        }
        if range == 0. && !self.open(goal) {
            return vec![];
        }
        SEARCH.with_borrow_mut(|search| self.search(a, b, start, goal, range, corner_clearance, search))
    }

    fn search(&self, a: Point, b: Point, start: usize, goal: usize, range: f32, corner_clearance: f64, search: &mut Search) -> Vec<Point> {
        let Search { nodes, touched, queue } = search;
        for i in touched.drain(..) {
            nodes[i].0 = u32::MAX;
        }
        queue.clear();
        if nodes.len() < self.cells.len() {
            nodes.resize(self.cells.len(), (u32::MAX, 0));
        }
        let h = |i: usize| {
            let x = (i / self.stride).abs_diff(goal / self.stride);
            let z = (i % self.stride).abs_diff(goal % self.stride);
            10 * x.max(z) + 4 * x.min(z)
        };
        nodes[start] = (0, start as u32);
        touched.push(start);
        queue.push(Reverse((h(start), h(start), start)));
        while let Some(Reverse((f, remaining, i))) = queue.pop() {
            let cost = f - remaining;
            if nodes[i].0 as usize != cost {
                continue;
            }
            let p = self.center(i);
            if i == goal || range > 0. && (p[0] - b[0]).hypot(p[1] - b[1]) < range {
                let mut line = vec![if i == goal { b } else { p }];
                let mut j = i;
                let mut last = line[0];
                while j != start {
                    let prev = nodes[j].1 as usize;
                    let q = if prev == start { a } else { self.center(prev) };
                    if !self.route_clear(q, last, corner_clearance) {
                        last = self.center(j);
                        line.push(last);
                    }
                    j = prev;
                }
                return line;
            }
            let stride = self.stride as isize;
            for dx in [-stride, 0, stride] {
                let Some(x) = i.checked_add_signed(dx).filter(|&x| x < self.cells.len()) else { continue };
                for dz in [-1, 0, 1] {
                    if dx == 0 && dz == 0 {
                        continue;
                    }
                    let Some(z) = i.checked_add_signed(dz).filter(|z| z / self.stride == i / self.stride) else { continue };
                    let j = x.wrapping_add_signed(dz);
                    let diagonal = dx != 0 && dz != 0;
                    let g = cost + if diagonal { 14 } else { 10 };
                    if nodes[j].0 as usize <= g {
                        continue;
                    }
                    if !(if diagonal { self.diagonal(i, x, z, j) } else { self.edge(i, j) }) {
                        continue;
                    }
                    if nodes[j].0 == u32::MAX {
                        touched.push(j);
                    }
                    nodes[j] = (g as u32, i as u32);
                    queue.push(Reverse((g + h(j), h(j), j)));
                }
            }
        }
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn doorway_and_corner() {
        let mut mask = [255; 60];
        for j in 0..5 {
            mask[4 * 6 + j] = 0;
        }
        let g = Grid { cells: &mask, stride: 6, mesh: false };
        let a = [0.75, 0.75];
        let b = [4.75, 0.75];
        assert!(!g.clear(a, b));
        assert!(!g.clear([1.75, 2.25], [2.25, 2.75]));
        let mut p = a;
        for &next in g.route(a, b, 0.).iter().rev() {
            assert!(g.clear(p, next));
            p = next;
        }
        assert_eq!(p, b);
        assert!(!g.clear(a, [f32::NAN, 1.]));
        assert!(!g.clear(a, [5., 0.]));
        assert!(!g.clear([2.25, 0.25], a));
    }
    #[test]
    fn merchant_return_keeps_the_turn_before_a_rounded_corner() {
        // 萌战神地图 7 原坐标。整段从角的西侧经过，五米分包后第二段经过东侧墙格。
        let stride = 466;
        let mut mask = vec![255; 198 * stride];
        mask[189 * stride + 465] = 0;
        let g = Grid { cells: &mask, stride, mesh: false };
        let a = [98.25, 232.25];
        let b = [91.5, 232.7];
        let half = [94.875, 232.475];
        assert!(g.clear(a, b));
        assert!(!g.clear(half, b));
        assert!(!g.clear(half, [94.47588, 232.50162]));
        assert_eq!(g.route(a, [91.5, 232.69], 0.), vec![[91.5, 232.69]]);
        for (mut from, to) in [(a, b), (b, a)] {
            let route = g.route(from, to, 0.);
            assert!(route.len() > 1);
            for &end in route.iter().rev() {
                let packets = ((end[0]-from[0]).hypot(end[1]-from[1]) / 5.).ceil() as usize;
                for left in (1..=packets).rev() {
                    let next = [0, 1].map(|k| from[k] + (end[k]-from[k]) / left as f32);
                    assert!(g.clear(from, next));
                    from = next;
                }
            }
            assert_eq!(from, to);
        }
    }
    #[test]
    fn heights_and_portals() {
        let mut mask = [255; 12];
        mask[0] &= !16;
        mask[1] &= !8;
        let g = Grid { cells: &mask, stride: 4, mesh: true };
        assert!(!g.clear([0., 0.], [0.5, 0.]));
        assert!(g.clear([0.5, 0.], [0., 0.]));
        let player = Grid { mesh: false, ..g };
        assert!(player.clear([0., 0.], [0.5, 0.]));
        assert!(!player.clear([0., 0.], [0., 1.]));
        assert!(!player.clear([0., 1.], [0., 0.]));
        assert!(Grid::read(&[0; 8], 1, 0, 0, false).is_none());
    }
}
