//! 两端共用半米格。低两位为玩家、NPC 通行，随后是正 X/Z 高差和四个有向门户。
use std::{cell::RefCell, cmp::Reverse, collections::BinaryHeap};

type Point = [f32; 2];

// 每步耗费 10 或 14，除以二后最长不重复路径也只需 29 位（8192² × 7）。
// 低三位记回退方向。按实际触及的页分配，搜索结束仅复用最多 256 KiB 的页。
const PAGE: usize = 256;
#[derive(Default)]
struct Search {
    pages: Vec<Option<Box<[u32; PAGE]>>>,
    used: Vec<usize>,
    spare: Vec<Box<[u32; PAGE]>>,
    queue: Frontier,
}

impl Search {
    #[inline]
    fn node(&self, i: usize) -> u32 {
        self.pages[i / PAGE].as_ref().map_or(u32::MAX, |page| page[i % PAGE])
    }

    #[inline]
    fn set(&mut self, i: usize, cost: usize, dir: usize) {
        let index = i / PAGE;
        let page = self.pages[index].get_or_insert_with(|| {
            self.used.push(index);
            self.spare.pop().unwrap_or_else(|| Box::new([u32::MAX; PAGE]))
        });
        page[i % PAGE] = ((cost as u32 / 2) << 3) | dir as u32;
    }

    fn release(&mut self) {
        for index in self.used.drain(..) {
            let mut page = self.pages[index].take().unwrap();
            if self.spare.len() < 256 {
                page.fill(u32::MAX);
                self.spare.push(page);
            }
        }
        for bucket in &mut self.queue.buckets {
            bucket.clear();
            if bucket.capacity() > 4096 { *bucket = BinaryHeap::new(); }
        }
    }
}

// 八方向距离满足三角不等式。每扩展一条代价为 10 或 14 的边，
// f = g + h 只会增加 0 到 28 的偶数。15 个循环桶刚好覆盖全部待选分值。
const BUCKETS: usize = 15;
#[derive(Default)]
struct Frontier {
    score: usize,
    buckets: [BinaryHeap<Reverse<u64>>; BUCKETS],
}

impl Frontier {
    fn reset(&mut self, score: usize) {
        for bucket in &mut self.buckets {
            bucket.clear();
        }
        self.score = score;
    }

    fn push(&mut self, score: usize, remaining: usize, cell: usize) {
        debug_assert!(score >= self.score && score - self.score <= 28 && score % 2 == 0);
        // 同分时按剩余距离、格编号升序，保持原来的逐点路线。
        // 地图最大 8192 × 8192 个半米格，两项均能以 32 位表示。
        let entry = (remaining as u64) << 32 | cell as u64;
        self.buckets[score / 2 % BUCKETS].push(Reverse(entry));
    }

    // 返回已走代价和格编号，调用方照常跳过后来已被更短路线替代的记录。
    fn pop(&mut self) -> Option<(usize, usize)> {
        for _ in 0..BUCKETS {
            if let Some(Reverse(entry)) = self.buckets[self.score / 2 % BUCKETS].pop() {
                let cost = self.score - (entry >> 32) as usize;
                return Some((cost, entry as u32 as usize));
            }
            self.score += 2;
        }
        None
    }
}

thread_local! { static SEARCH: RefCell<Search> = RefCell::default(); }

// 服务端可单独编译本文件，不依赖客户端的分页资源和渲染模块。
pub(crate) trait GridFlags: Sync {
    fn flag(&self, raw: &[u8], x: usize, z: usize, mesh: bool) -> u8;
}

#[derive(Clone, Copy)]
pub struct Grid<'a> {
    cells: &'a [u8],
    paged: Option<(&'a dyn GridFlags, usize)>,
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
        Some(Self { paged: None, cells: &raw[8..], stride: h * 2, mesh })
    }

    pub(crate) fn paged(raw: &'a [u8], routes: &'a dyn GridFlags, w:usize, h:usize, mesh:bool)->Self {
        Self { cells:raw, paged:Some((routes,w*h*4)), stride:h*2, mesh }
    }
    #[inline]
    fn len(&self)->usize {
        self.paged.map_or(self.cells.len(), |(_,len)|len)
    }
    #[inline]
    fn flag(&self, i:usize)->u8 {
        if let Some((routes,_))=self.paged {
            routes.flag(self.cells,i/self.stride,i%self.stride,self.mesh)
        } else {
            self.cells[i]
        }
    }
    fn index(&self, [x, z]: Point) -> Option<usize> {
        if !(x >= 0. && z >= 0. && x * 2. < (self.len() / self.stride) as f32 && z * 2. < self.stride as f32) {
            return None;
        }
        Some((x * 2.) as usize * self.stride + (z * 2.) as usize)
    }
    fn center(&self, i: usize) -> Point {
        [(i / self.stride) as f32 * 0.5 + 0.25, (i % self.stride) as f32 * 0.5 + 0.25]
    }
    fn open(&self, i: usize) -> bool {
        self.flag(i) & (1 << self.mesh as u8) != 0
    }

    fn edge(&self, i: usize, j: usize) -> bool {
        let z = i.abs_diff(j) == 1;
        self.open(j) && self.flag(i.min(j)) & (4 << z as u8) != 0 && (!self.mesh || self.flag(i) & (16 << (2 * z as u8 + (j < i) as u8)) != 0)
    }
    fn diagonal(&self, i: usize, x: usize, z: usize, j: usize) -> bool {
        self.edge(i, x) && self.edge(i, z) && self.edge(x, j) && self.edge(z, j)
    }

    // 经典版点击落点修正只考虑从角色实际位置可到达的区域。对角移动也要求两条正交边可通。
    pub fn reachable(&self, a: Point) -> Vec<bool> {
        let mut seen = vec![false; self.len()];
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
        let mut left_x = (i / self.stride).abs_diff(end / self.stride);
        let mut left_z = (i % self.stride).abs_diff(end % self.stride);
        while i != end {
            let cross_x = left_x != 0;
            let cross_z = left_z != 0;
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
                left_x -= 1;
                x += 1.;
            }
            if step_z {
                j = j.wrapping_add_signed(sz);
                left_z -= 1;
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
        for (v, n) in b.iter_mut().zip([self.len() / self.stride, self.stride]) {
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
        SEARCH.with_borrow_mut(|search| {
            let path = self.search(a, b, start, goal, range, corner_clearance, search);
            search.release();
            path
        })
    }

    fn search(&self, a: Point, b: Point, start: usize, goal: usize, range: f32, corner_clearance: f64, search: &mut Search) -> Vec<Point> {
        search.pages.resize_with(self.len().div_ceil(PAGE), || None);
        let stride = self.stride as isize;
        let offsets = [-stride - 1, -stride, -stride + 1, -1, 1, stride - 1, stride, stride + 1];
        let h = |i: usize| {
            let x = (i / self.stride).abs_diff(goal / self.stride);
            let z = (i % self.stride).abs_diff(goal % self.stride);
            10 * x.max(z) + 4 * x.min(z)
        };
        search.set(start, 0, 0);
        let distance = h(start);
        search.queue.reset(distance);
        search.queue.push(distance, distance, start);
        while let Some((cost, i)) = search.queue.pop() {
            if (search.node(i) >> 3) as usize != cost / 2 {
                continue;
            }
            let p = self.center(i);
            let dx = p[0] - b[0];
            let dz = p[1] - b[1];
            // 方框只排除确定超出半径的格子，临界处沿用原来的 hypot 和严格小于。
            if i == goal || dx.abs() < range && dz.abs() < range && dx.hypot(dz) < range {
                let mut line = vec![if i == goal { b } else { p }];
                let mut j = i;
                let mut last = line[0];
                while j != start {
                    let prev = j.wrapping_sub_signed(offsets[(search.node(j) & 7) as usize]);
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
            let col = i % self.stride;
            let first = if col == 0 { 0 } else { -1 };
            let last = if col + 1 == self.stride { 0 } else { 1 };
            for dx in [-stride, 0, stride] {
                let Some(x) = i.checked_add_signed(dx).filter(|&x| x < self.len()) else { continue };
                for dz in first..=last {
                    if dx == 0 && dz == 0 {
                        continue;
                    }
                    let z = i.wrapping_add_signed(dz);
                    let j = x.wrapping_add_signed(dz);
                    let diagonal = dx != 0 && dz != 0;
                    let g = cost + if diagonal { 14 } else { 10 };
                    if (search.node(j) >> 3) as usize <= g / 2 {
                        continue;
                    }
                    if !(if diagonal { self.diagonal(i, x, z, j) } else { self.edge(i, j) }) {
                        continue;
                    }
                    let dir = if dx < 0 { dz + 1 } else if dx > 0 { dz + 6 } else if dz < 0 { 3 } else { 4 };
                    search.set(j, g, dir as usize);
                    let distance = h(j);
                    search.queue.push(g + distance, distance, j);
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
        let g = Grid { paged: None, cells: &mask, stride: 6, mesh: false };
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
        let g = Grid { paged: None, cells: &mask, stride, mesh: false };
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
        let g = Grid { paged: None, cells: &mask, stride: 4, mesh: true };
        assert!(!g.clear([0., 0.], [0.5, 0.]));
        assert!(g.clear([0.5, 0.], [0., 0.]));
        let player = Grid { mesh: false, ..g };
        assert!(player.clear([0., 0.], [0.5, 0.]));
        assert!(!player.clear([0., 0.], [0., 1.]));
        assert!(!player.clear([0., 1.], [0., 0.]));
        assert!(Grid::read(&[0; 8], 1, 0, 0, false).is_none());
    }

    #[test]
    fn frontier_matches_total_order_across_wrap_and_reset() {
        let mut frontier = Frontier::default();
        let mut reference = BinaryHeap::new();
        // 模拟上次提前找到终点，留在其它桶的旧节点不能污染下一张地图。
        frontier.reset(30);
        frontier.push(58, 28, 7);
        frontier.reset(114_674);
        frontier.push(114_674, 114_674, 1);
        reference.push(Reverse((114_674, 114_674, 1)));
        for _ in 0..65 {
            let Reverse((score, h, id)) = reference.pop().unwrap();
            assert_eq!(frontier.pop(), Some((score - h, id)));
            for (delta, h, cell) in [(28, 114_674, 67_108_863), (2, 6, 9), (0, 6, 7), (0, 6, 2), (0, 0, 8)] {
                frontier.push(score + delta, h, cell);
                reference.push(Reverse((score + delta, h, cell)));
            }
            while matches!(reference.peek(), Some(Reverse((f, _, _))) if *f == score) {
                let Reverse((f, h, id)) = reference.pop().unwrap();
                assert_eq!(frontier.pop(), Some((f - h, id)));
            }
        }
        while let Some(Reverse((f, h, id))) = reference.pop() {
            assert_eq!(frontier.pop(), Some((f - h, id)));
        }
        assert_eq!(frontier.pop(), None);
    }

    #[test]
    fn detour_never_wraps_across_row_ends() {
        let mut cells = [0; 8 * 4];
        cells[3] = 255;
        cells[4] = 255;
        for mesh in [false, true] {
            let grid = Grid { paged: None, cells: &cells, stride: 4, mesh };
            for (a, b) in [(grid.center(3), grid.center(4)), (grid.center(4), grid.center(3))] {
                assert!(grid.route(a, b, 0.).is_empty());
            }
        }
    }

    #[test]
    fn interaction_range_excludes_exact_boundary() {
        let mut cells = [255; 6 * 2];
        cells[8..].fill(0);
        let grid = Grid { paged: None, cells: &cells, stride: 2, mesh: false };
        let (from, to) = (grid.center(0), grid.center(8));
        assert!(grid.route(from, to, 0.5).is_empty());
        assert_eq!(grid.route(from, to, 0.5f32.next_up()), [grid.center(6)]);
    }
}
