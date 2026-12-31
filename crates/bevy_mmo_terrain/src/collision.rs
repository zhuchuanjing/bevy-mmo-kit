//! 从场景的实体三角面还原碰撞，按水平位置分桶。射线使用 Bevy 自带的双面网格求交。
use crate::{grid::Grid, support_index::{self, Tile}};
use bevy::{
    math::Affine3A,
    picking::mesh_picking::ray_cast::{Backfaces, RayMeshHit, ray_mesh_intersection},
    prelude::*,
};
use std::{collections::HashMap, io, sync::{Arc, OnceLock}};

mod pages;
use pages::WALL_INDEX;
pub(super) use pages::SUPPORT_INDEX;

// 同桶的相邻墙面和地面共用顶点。索引直接交给 Bevy，不在每次移动或点击时解压。
#[derive(Default)]
struct Bucket {
    data: OnceLock<Faces>,
    packed: Option<Packed>,
    support: Option<Arc<Tile>>,
    // 机关后加在静态面之后。静态页释放时保留当前姿态的尾段。
    dynamic: usize,
}

struct Packed {
    source: Arc<[u8]>,
    start: usize,
    points: usize,
    indices: usize,
}

impl Bucket {
    fn ready(vertices: Vec<[f32; 3]>) -> Self {
        Self { data: OnceLock::from(Faces { vertices, ids: Vec::new() }), ..Default::default() }
    }

    // 只有实际射线、脚步或机关访问的四米桶才分配顶点。未命中近场也能同步检查远处目标。
    fn faces(&self) -> &Faces {
        self.data.get_or_init(|| {
            if let Some(page) = &self.support {
                let mut faces = Faces { vertices: page.vertices(), ids: Vec::new() };
                faces.pack();
                return faces;
            }
            let Some(p) = &self.packed else { return Faces::default() };
            let (points, indices) = p.source[p.start..].split_at(p.points);
            let vertices = points.chunks_exact(12).map(|row| {
                std::array::from_fn(|i| f32::from_le_bytes(row[4*i..4*i+4].try_into().unwrap()))
            }).collect();
            Faces { vertices, ids: indices[..p.indices].to_vec() }
        })
    }
}
impl std::ops::Deref for Bucket {
    type Target = Faces;
    fn deref(&self) -> &Faces { self.faces() }
}
impl std::ops::DerefMut for Bucket {
    fn deref_mut(&mut self) -> &mut Faces {
        self.faces();
        self.data.get_mut().unwrap()
    }
}

#[derive(Default)]
struct Faces {
    vertices: Vec<[f32; 3]>,
    ids: Vec<u8>,
}

impl Faces {
    fn pack(&mut self) {
        self.vertices.shrink_to_fit();
        if self.vertices.len() < 6 || !self.ids.is_empty() { return; }
        let mut ids = Vec::with_capacity(self.vertices.len());
        let mut unique = Vec::new();
        let mut table = HashMap::new();
        for &v in &self.vertices {
            let index = *table.entry(v.map(f32::to_bits)).or_insert_with(|| {
                unique.push(v);
                unique.len() - 1
            });
            let Ok(index) = u8::try_from(index) else { return };
            ids.push(index);
        }
        if unique.len() * 12 + ids.len() >= self.vertices.len() * 12 { return; }
        unique.shrink_to_fit();
        self.vertices = unique;
        self.ids = ids;
    }

    fn expanded(&self) -> std::borrow::Cow<'_, [[f32; 3]]> {
        if self.ids.is_empty() {
            return std::borrow::Cow::Borrowed(&self.vertices);
        }
        std::borrow::Cow::Owned(self.ids.iter().map(|&i| self.vertices[i as usize]).collect())
    }

    fn hit(&self, ray: Ray3d) -> Option<RayMeshHit> {
        let indices = (!self.ids.is_empty()).then_some(self.ids.as_slice());
        ray_mesh_intersection(ray, &Affine3A::IDENTITY, &self.vertices, None, indices, None, Backfaces::Include)
    }
}

#[derive(Default)]
pub struct Models {
    walls: HashMap<IVec2, Bucket>,
    triangles: HashMap<IVec2, Bucket>,
    decks: HashMap<IVec2, f32>,
    pages: HashMap<IVec2, Arc<Tile>>,
    directory: Option<Box<pages::Index>>,
}

const WALL: &[u8; 8] = b"\xff\xff\xff\xffWAL1";

pub(super) fn check_removed(data: &[u8], offset: usize, removed: &[u8]) -> io::Result<()> {
    use sha2::{Digest, Sha256};
    if data.get(offset..offset+32) != Some(&Sha256::digest(removed)[..]) {
        return Err(io::Error::other("碰撞分区和机关移除记录不符"));
    }
    Ok(())
}

pub(super) fn strip_walls(data: &mut Vec<u8>, removed: &[u8]) -> io::Result<()> {
    if !data.starts_with(WALL) && !data.starts_with(WALL_INDEX) {
        return super::gate_frames::strip::<36>(data, removed);
    }
    check_removed(data, 16, removed)
}

fn wall_buckets(raw: &[u8], w: usize, h: usize) -> io::Result<HashMap<IVec2, Bucket>> {
    let bad = || io::Error::other(format!("walls.bin 墙面桶无效，尺寸 {w}×{h}，长度 {}", raw.len()));
    let mut bytes = raw.get(8..).ok_or_else(bad)?;
    fn take<'a>(src: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (data, rest) = src.split_at_checked(n)?;
        *src = rest;
        Some(data)
    }
    let pair = |b: &[u8]| u16::from_le_bytes([b[0], b[1]]);
    let count = |b: &[u8]| u32::from_le_bytes(b[..4].try_into().unwrap()) as usize;
    let header = take(&mut bytes, 40).ok_or_else(bad)?;
    let n = count(&header[4..]);
    if pair(header) as usize != w || pair(&header[2..]) as usize != h || n > bytes.len() / 27 {
        return Err(bad());
    }
    let mut walls = HashMap::with_capacity(n);
    let source: Arc<[u8]> = raw.into();
    for _ in 0..n {
        let row = take(&mut bytes, 12).ok_or_else(bad)?;
        let cell = IVec2::new(pair(row) as i16 as i32, pair(&row[2..]) as i16 as i32);
        let len = count(&row[4..]);
        let size = count(&row[8..]);
        if !(0..=(w / 8) as i32).contains(&cell.x) || !(-(h.div_ceil(8) as i32)..=0).contains(&cell.y)
            || len == 0 || (if size == 0 { len % 3 != 0 } else { size % 3 != 0 || len > 256 }) {
            return Err(bad());
        }
        let points = take(&mut bytes, len.checked_mul(12).ok_or_else(bad)?).ok_or_else(bad)?;
        let ids = take(&mut bytes, size).ok_or_else(bad)?;
        if ids.iter().any(|&id| id as usize >= len) {
            return Err(bad());
        }
        if !points.chunks_exact(4).all(|p| f32::from_le_bytes(p.try_into().unwrap()).abs() <= 16384.) {
            return Err(bad());
        }
        let start = raw.len() - bytes.len() - size - points.len();
        let packed = Packed { source: source.clone(), start, points: points.len(), indices: size };
        if walls.insert(cell, Bucket { packed: Some(packed), ..Default::default() }).is_some() {
            return Err(bad());
        }
    }
    if !bytes.is_empty() { return Err(bad()); }
    Ok(walls)
}

impl Models {
    pub fn add_layer(&mut self, layer: &Self) -> io::Result<()> {
        for (to, from) in [(&mut self.walls, &layer.walls), (&mut self.triangles, &layer.triangles)] {
            for (&cell, vertices) in from {
                let bucket = to.entry(cell).or_default();
                let mut merged = bucket.expanded().into_owned();
                let incoming = vertices.expanded();
                let dynamic = bucket.dynamic + incoming.len();
                merged.extend_from_slice(&incoming);
                *bucket = Bucket::ready(merged);
                bucket.dynamic = dynamic;
                bucket.pack();
            }
        }
        for (id, height) in layer.heights() {
            if self.deck(id).is_some() {
                return Err(io::Error::other(format!("重叠的机关支撑格 {id}")));
            }
            self.decks.insert(id, height);
        }
        Ok(())
    }

    pub fn remove_layer(&mut self, layer: &Self) {
        for (to, from) in [(&mut self.walls, &layer.walls), (&mut self.triangles, &layer.triangles)] {
            for (cell, vertices) in from {
                let bucket = to.get_mut(cell).unwrap();
                let n = if vertices.ids.is_empty() { vertices.vertices.len() } else { vertices.ids.len() };
                let mut merged = bucket.expanded().into_owned();
                debug_assert!(merged.ends_with(&vertices.expanded()));
                merged.truncate(merged.len() - n);
                if merged.is_empty() {
                    to.remove(cell);
                } else {
                    let dynamic = bucket.dynamic - n;
                    *bucket = Bucket::ready(merged);
                    bucket.dynamic = dynamic;
                    bucket.pack();
                }
            }
        }
        for (id, _) in layer.heights() { self.decks.remove(&id); }
    }

    fn cell(p: Vec2) -> IVec2 {
        (p / 4.).floor().as_ivec2()
    }

    pub fn read(raw: &[u8], surfaces: &[u8], size: [usize; 2]) -> io::Result<Self> {
        Self::decode(raw, surfaces, size, false)
    }

    // 活动层只展开当帧引用的段。移除时要精确恢复桶尾，不能让常驻的分区索引持有动态面。
    pub(super) fn read_layer(raw: &[u8], surfaces: &[u8], size: [usize; 2]) -> io::Result<Self> {
        Self::decode(raw, surfaces, size, true)
    }

    fn decode(raw: &[u8], surfaces: &[u8], [w, h]: [usize; 2], dynamic: bool) -> io::Result<Self> {
        if raw.starts_with(WALL_INDEX) || surfaces.starts_with(SUPPORT_INDEX) {
            let directory = pages::Index::read(raw, surfaces, [w, h])?;
            return Ok(Self { directory: Some(Box::new(directory)), ..Default::default() });
        }
        let indexed = raw.starts_with(WALL);
        if (!indexed && raw.len() % 36 != 0) || w == 0 || h == 0 {
            return Err(io::Error::other("walls.bin 碰撞三角面长度或地图尺寸错误"));
        }
        let mut result = Self::default();
        let raw = if indexed {
            result.walls = wall_buckets(raw, w, h)?;
            &[][..]
        } else { raw };
        for record in raw.chunks_exact(36) {
            let mut words = record.chunks_exact(4).map(|v| f32::from_le_bytes(v.try_into().unwrap()));
            let tri: [Vec3; 3] = std::array::from_fn(|_| Vec3::new(words.next().unwrap(), words.next().unwrap(), words.next().unwrap()));
            if tri.iter().any(|p| !p.is_finite() || p.abs().max_element() > 16384.) {
                return Err(io::Error::other("walls.bin 顶点坐标无效"));
            }
            let [p, q, r] = tri.map(|v| v.xz());
            let a = Self::cell(p.min(q).min(r).max(Vec2::new(0., -(h as f32) * 0.5)));
            let b = Self::cell(p.max(q).max(r).min(Vec2::new(w as f32 * 0.5, 0.)));
            for u in a.x..=b.x {
                for v in a.y..=b.y {
                    result.walls.entry(IVec2::new(u, v)).or_default().vertices.extend(tri.map(|v| v.to_array()));
                }
            }
        }
        let cells = w.checked_mul(h).ok_or_else(|| io::Error::other("支撑面地图尺寸溢出"))?;
        if !indexed {
            for bucket in result.walls.values_mut() { bucket.pack(); }
        }
        if !dynamic && let Some(pages) = support_index::tiles(surfaces, w, h)? {
            result.triangles = pages.iter().map(|(&cell, tile)| (cell, Bucket {
                support: Some(tile.clone()), ..Default::default()
            })).collect();
            result.pages = pages;
            return Ok(result);
        }
        super::support_index::visit(surfaces, |run| {
            let mut data = run.triangle.chunks_exact(4).map(|p| f32::from_le_bytes(p.try_into().unwrap()));
            let tri: [[f32; 3]; 3] = std::array::from_fn(|_| std::array::from_fn(|_| data.next().unwrap()));
            if run.first >= cells || run.count > cells - run.first || !tri.iter().flatten().all(|p| p.is_finite()) {
                return Err(io::Error::other(format!("surfaces.bin 支撑段起点 {} 长度 {} 或顶点无效", run.first, run.count)));
            }
            let mut last = None;
            for i in 0..run.count {
                let id = run.first + i;
                let height = run.height(i)?;
                let cell = IVec2::new((id / h) as i32, (id % h) as i32);
                if !height.is_finite() || result.decks.insert(cell, height).is_some() {
                    return Err(io::Error::other(format!("surfaces.bin 支撑格 {id} 无效或重复")));
                }
                let bucket = Self::cell(Vec2::new(cell.x as f32 + 0.5, -cell.y as f32 - 0.5) * 0.5);
                // 连续格在同一桶内只登记一次三角形，跨桶时保留原有顺序。
                if last != Some(bucket) {
                    let vertices = &mut result.triangles.entry(bucket).or_default().vertices;
                    if !vertices.chunks_exact(3).any(|t| t == tri) {
                        vertices.extend(tri);
                    }
                    last = Some(bucket);
                }
            }
            Ok(())
        })?;
        for bucket in result.triangles.values_mut() { bucket.pack(); }
        Ok(result)
    }

    // 半米格限定通路。每段再用 Bevy 网格射线检查身前的低栏和墙面，覆盖跨桶移动。
    fn obstructed(&self, from: Vec2, delta: Vec2, elevation: &impl Fn(Vec2) -> f32) -> bool {
        if !self.ready_at(from) || !self.ready_at(from + delta) {
            return true;
        }
        let Ok(dir) = Dir3::new(Vec3::new(delta.x, 0., -delta.y)) else { return false };
        let length = delta.length();
        let bucket = |p: Vec2| Self::cell(Vec2::new(p.x, -p.y));
        let a = bucket(from);
        let b = bucket(from + delta);
        let mut meshes = [self.walls.get(&a), None];
        if b != a {
            meshes[1] = self.walls.get(&b);
        }
        if meshes.iter().all(Option::is_none) {
            return false;
        }
        let floor = elevation(from);
        for vertices in meshes.into_iter().flatten() {
            let blocked = |level| {
                let ray = Ray3d::new(Vec3::new(from.x, level, -from.y), dir);
                vertices.hit(ray)
                    .is_some_and(|hit| hit.distance <= length && hit.normal.y.abs() < 0.65)
            };
            if blocked(floor + 1.4) {
                return true;
            }
            if blocked(floor + 0.4) {
                // 已通过半米格边检查的上行台阶，低射线可能只击中踏面前缘。
                // 必须有实际落脚高度，且在该面上方和头部均无墙体。
                let landing = elevation(from + delta);
                if landing <= floor || landing - floor > 0.605 || blocked(landing + 0.02) || blocked(landing + 1.4) {
                    return true;
                }
            }
        }
        false
    }

    fn deck(&self, cell: IVec2) -> Option<f32> {
        self.decks.get(&cell).copied().or_else(|| {
            let (key, slot) = support_index::locate(cell);
            self.pages.get(&key)?.height(slot)
        })
    }

    fn heights(&self) -> impl Iterator<Item = (IVec2, f32)> + '_ {
        self.decks.iter().map(|(&id, &height)| (id, height)).chain(self.pages.iter().flat_map(|(&key, tile)| {
            let origin = IVec2::new(key.x, -key.y-1) * 8;
            (0..64u8).filter_map(move |slot| {
                let offset = IVec2::new(i32::from(slot/8), i32::from(slot%8));
                tile.height(slot).map(|height| (origin+offset, height))
            })
        }))
    }

    pub fn has_support(&self, p: Vec2) -> bool {
        self.deck((p * 2.).floor().as_ivec2()).is_some()
    }

    // 只取脚下同一层的支撑面。上层屋顶、桥下河床不会吸附角色。
    pub fn floor(&self, p: Vec2, level: f32) -> f32 {
        self.support(p, level, Vec3::Y).0
    }

    // 高度场沿 (1,0) 至 (0,1) 的对角线切分，世界 Z 轴在 Bevy 中反向。
    pub fn terrain_normal(heights: &[f32], [nx, nz]: [usize; 2], origin: Vec2, size: Vec2, p: Vec2) -> Vec3 {
        let limit = Vec2::new((nx - 1) as f32, (nz - 1) as f32);
        let q = ((p - origin) / size * limit).clamp(Vec2::ZERO, limit);
        let x = (q.x as usize).min(nx - 2);
        let z = (q.y as usize).min(nz - 2);
        let h = &heights[x * nz + z..];
        let slope = if (q.x - x as f32) + (q.y - z as f32) <= 1. {
            Vec2::new(h[nz] - h[0], h[1] - h[0])
        } else {
            Vec2::new(h[nz + 1] - h[1], h[nz + 1] - h[nz])
        } * limit / size;
        Vec3::new(-slope.x, 1., slope.y).normalize_or(Vec3::Y)
    }

    pub fn support(&self, p: Vec2, level: f32, terrain_normal: Vec3) -> (f32, Vec3) {
        let deck = self.deck((p * 2.).floor().as_ivec2());
        // 只有离散支撑高度时无法从河床推断桥面坡度。
        let base = deck.map_or((level, terrain_normal), |y| (y, Vec3::Y));
        let Some(vertices) = self.triangles.get(&Self::cell(Vec2::new(p.x, -p.y))) else { return base };
        let ray = Ray3d::new(Vec3::new(p.x, base.0 + 0.35, -p.y), Dir3::NEG_Y);
        vertices.hit(ray)
            .filter(|hit| hit.distance <= 0.7 && hit.normal.y.abs() > 0.65)
            .map_or(base, |hit| {
                let n = if hit.normal.y < 0. { -hit.normal } else { hit.normal };
                (hit.point.y, n.normalize_or(Vec3::Y))
            })
    }

    /// 只求射线落点，保留命中高度和侧墙，不对落点作通路或角色位置修正。
    pub fn pick_ground(
        &self,
        ray: Ray3d,
        max_distance: f32,
        heights: &[f32],
        [nx, nz]: [usize; 2],
        origin: Vec2,
        size: Vec2,
    ) -> Option<Vec3> {
        if nx < 2 || nz < 2 || nx.checked_mul(nz) != Some(heights.len())
            || !size.is_finite() || size.min_element() <= 0. || !origin.is_finite()
            || !ray.origin.is_finite() || !ray.direction.is_finite()
            || !max_distance.is_finite() || max_distance <= 0.
        {
            return None;
        }
        let mut nearest = None;
        let mut limit = max_distance;
        let mut check = |intersection: Option<RayMeshHit>| {
            if let Some(hit) = intersection && hit.distance > 0. && hit.distance <= limit {
                nearest = Some(hit.point);
                limit = hit.distance;
            }
        };
        let a = ray.origin.xz();
        let b = ray.get_point(max_distance).xz();
        // 模型桶按 Bevy XZ 编号。射线可从地图外射入，边界上同时检查相邻桶。
        let bound = IVec2::splat(4096);
        crossed_cells(a / 4., b / 4., -bound, bound, |cell| {
            for mesh in [self.walls.get(&cell), self.triangles.get(&cell)].into_iter().flatten() {
                check(mesh.hit(ray));
            }
        });
        // 高度场使用 Unity 的正 Z，以及与 terrain::chunks 相同的对角线和绕序。
        let last = IVec2::new((nx - 1) as i32, (nz - 1) as i32);
        let unit = size / last.as_vec2();
        let grid = |p: Vec2| (Vec2::new(p.x, -p.y) - origin) / unit;
        let vertex = |x: usize, z: usize| [
            origin.x + x as f32 * unit.x, heights[x * nz + z], -(origin.y + z as f32 * unit.y),
        ];
        crossed_cells(grid(a), grid(b), IVec2::ZERO, last - IVec2::ONE, |cell| {
            let (x, z) = (cell.x as usize, cell.y as usize);
            let right = vertex(x + 1, z);
            let up = vertex(x, z + 1);
            check(ray_mesh_intersection::<u32>(ray, &Affine3A::IDENTITY,
                &[vertex(x, z), right, up, vertex(x + 1, z + 1), up, right], None, None, None, Backfaces::Cull));
        });
        // 命中点之前的未载页可能含有更近的墙面，禁止穿过空白区域拾取。
        if let (Some(index), Some(hit)) = (&self.directory, nearest) {
            let mut ready = true;
            crossed_cells(a / 4., hit.xz() / 4., -bound, bound, |cell| {
                ready &= index.bucket_ready(cell);
            });
            if !ready { return None; }
        }
        nearest
    }
}

// 每列仅扫描线段穿过的行。包含恰好落在边界、角点及垂直射线下的相邻格。
fn crossed_cells(a: Vec2, b: Vec2, min: IVec2, max: IVec2, mut visit: impl FnMut(IVec2)) {
    let (start, end) = if a.x <= b.x { (a, b) } else { (b, a) };
    let delta = end - start;
    let lower = |v: f32| (v.ceil() as i32).saturating_sub(1);
    for x in lower(start.x).max(min.x)..=(end.x.floor() as i32).min(max.x) {
        let (left, right) = if delta.x == 0. {
            (start.y, end.y)
        } else {
            let y = |u: f32| start.y + delta.y * ((u - start.x) / delta.x).clamp(0., 1.);
            (y(x as f32), y(x as f32 + 1.))
        };
        for z in lower(left.min(right)).max(min.y)..=(left.max(right).floor() as i32).min(max.y) {
            visit(IVec2::new(x, z));
        }
    }
}

pub struct Blocking {
    routes: Option<crate::grid_pages::Routes>,
    pub raw: Vec<u8>,
    map: i32,
    width: usize,
    height: usize,
    portals: bool,
}

impl Blocking {
    pub fn from_bytes(file: &str, raw: Vec<u8>, map: i32, width: usize, height: usize, portals: bool) -> io::Result<Self> {
        if raw.starts_with(crate::grid_pages::MAGIC) {
            let routes = crate::grid_pages::Routes::parse(&raw, map, width, height)?;
            return Ok(Self { routes:Some(routes), raw, map, width, height, portals });
        }
        Grid::read(&raw, map, width, height, portals)
            .ok_or_else(|| io::Error::other(format!("{file} 地图编号、尺寸或长度无效，预期 {width}×{height}，实际 {} 字节", raw.len())))?;
        Ok(Self { routes:None, raw, map, width, height, portals })
    }
    pub(crate) fn gate_offset(&self, i: usize) -> Option<usize> {
        if i >= 4*self.width*self.height {return None;}
        let stride = self.height*2;
        match &self.routes {
            None => Some(i+8),
            Some(r) => r.gate(&self.raw,i/stride,i%stride),
        }
    }
    pub fn pending_pages(&self, center:Vec2, radius:f32)->Vec<String>{
        self.routes.as_ref().map_or_else(Vec::new, |r| r.pending(center,radius))
    }
    pub fn retain_pages(&mut self, center:Vec2, radius:f32) {
        if let Some(r)=&mut self.routes {r.retain(center,radius);}
    }
    pub fn install_page(&mut self, name:&str, data:&[u8])->io::Result<bool>{
        if let Some(r)=&mut self.routes {return r.install(&self.raw,self.height*2,name,data);}
        Ok(false)
    }
    pub fn ready_at(&self, p:Vec2)->bool{
        self.routes.as_ref().is_none_or(|r| p.is_finite() && p.min_element()>=0. && p.x<self.width as f32 && p.y<self.height as f32 && r.ready(p))
    }
    // 将角色可达的半米格投影到原版落点修正所需的整米格。
    pub fn route_cells(&self, reachable: &[bool]) -> Vec<u8> {
        let stride = self.height * 2;
        let mut cells = Vec::with_capacity(self.width * self.height);
        for pair in reachable.chunks_exact(stride * 2) {
            for i in (0..stride).step_by(2) {
                cells.push(u8::from([i, i + 1, i + stride, i + stride + 1].iter().all(|&k| pair[k])));
            }
        }
        cells
    }

    pub fn grid(&self) -> Grid<'_> {
        if let Some(r)=&self.routes {return Grid::paged(&self.raw,r,self.width,self.height,self.portals);}
        Grid::read(&self.raw, self.map, self.width, self.height, self.portals).unwrap()
    }
    // 攻击视线按服务端 NPC 的有向门户检查，玩家移动仍沿用 grid()。
    pub fn npc_grid(&self) -> Grid<'_> {
        if let Some(r)=&self.routes {return Grid::paged(&self.raw,r,self.width,self.height,true);}
        Grid::read(&self.raw, self.map, self.width, self.height, true).unwrap()
    }

    pub fn step(&self, mut p: Vec2, delta: Vec2, models: &Models, elevation: impl Fn(Vec2) -> f32) -> Vec2 {
        if !delta.is_finite() || delta.length_squared() > (self.width * self.width + self.height * self.height) as f32 {
            return p;
        }
        let grid = self.grid();
        let clear = |a: Vec2, d: Vec2| self.ready_at(a) && self.ready_at(a+d) && grid.clear(a.to_array(), (a + d).to_array()) && !models.obstructed(a, d, &elevation);
        if delta.length_squared() <= 0.15 * 0.15 && clear(p, delta) {
            return p + delta;
        }
        let origin = p;
        let n = (delta.length() / 0.15).ceil().max(1.) as usize;
        let d = delta / n as f32;
        for _ in 0..n {
            let before = p;
            for v in [d, Vec2::new(d.x, 0.), Vec2::new(0., d.y)] {
                if v != Vec2::ZERO && clear(p, v) {
                    p += v;
                    break;
                }
            }
            if !grid.clear(origin.to_array(), p.to_array()) {
                return before;
            }
            if before == p {
                break;
            }
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compressed_support_crosses_tiles_and_rows_without_eager_meshes() {
        let mut raw = b"\xff\xff\xff\xffSRF1".to_vec();
        for n in [5u32, 1, 5] { raw.extend(n.to_le_bytes()); }
        for c in [0f32, 0., 0., 1., 0., 0., 0., 0., -1.] { raw.extend(c.to_le_bytes()); }
        for n in 0..5 { raw.extend((n as f32).to_le_bytes()); }
        raw.extend([7,0,0,0,0,0,0,133,0,0]);
        let layer = Models::read(&[], &raw, [2,10]).unwrap();
        assert_eq!(layer.pages.len(), 2);
        assert!(layer.triangles.values().all(|b| b.data.get().is_none()));
        for id in 0..20 {
            let value = if (7..12).contains(&id) { Some((id-7) as f32) } else { None };
            assert_eq!(layer.deck(IVec2::new(id/10, id%10)), value);
        }
        assert_eq!(layer.triangles[&IVec2::new(0,-1)].vertices.len(), 3);
        assert!(layer.triangles[&IVec2::new(0,-2)].data.get().is_none());
        let mut map = Models::default();
        map.add_layer(&layer).unwrap();
        assert_eq!(map.deck(IVec2::new(1, 1)), Some(4.));
        map.remove_layer(&layer);
        assert!(map.deck(IVec2::new(1, 1)).is_none());
        let mut repeated = raw.clone();
        repeated[8] = 10;
        repeated.extend_from_slice(&raw[raw.len()-10..]);
        assert!(Models::read(&[], &repeated, [2,10]).is_err());
        raw[8] = 6;
        let n = raw.len();
        raw[n-3] = 134;
        assert!(Models::read(&[], &raw, [2,10]).is_err());
    }

    #[test]
    fn wall_index_preserves_order_and_checks_gate_and_lengths() {
        use sha2::{Digest, Sha256};
        let mut data = WALL.to_vec();
        data.extend([16, 0, 16, 0, 1, 0, 0, 0]);
        let remove = vec![1;36];
        data.extend(Sha256::digest(&remove));
        data.extend([0,0,255,255, 3,0,0,0, 6,0,0,0]);
        let v = [[0f32,1.,-1.],[0.,0.,-1.],[1.,0.,-1.]];
        for x in v.into_iter().flatten() { data.extend(x.to_le_bytes()); }
        data.extend([0,1,2,2,1,0]);
        strip_walls(&mut data, &remove).unwrap();
        assert!(strip_walls(&mut data, &[]).is_err());
        let buckets = wall_buckets(&data, 16, 16).unwrap();
        assert!(buckets[&IVec2::new(0,-1)].data.get().is_none());
        assert_eq!(&*buckets[&IVec2::new(0,-1)].expanded(), &[v[0],v[1],v[2],v[2],v[1],v[0]]);
        assert!(wall_buckets(&data, 15, 16).is_err());
        for i in 0..data.len() { assert!(wall_buckets(&data[..i], 16, 16).is_err()); }
        *data.last_mut().unwrap() = 3;
        assert!(wall_buckets(&data, 16, 16).is_err());
    }

    #[test]
    fn sight_respects_directed_portals_without_changing_player_grid() {
        let raw = vec![2, 0, 0, 0, 1, 0, 1, 0, 7 | 16, 3, 7, 3];
        let map = Blocking::from_bytes("测试", raw, 2, 1, 1, false).unwrap();
        let (a, b) = ([0.25, 0.25], [0.75, 0.25]);
        assert!(map.grid().clear(a, b) && map.grid().clear(b, a));
        assert!(map.npc_grid().clear(a, b));
        assert!(!map.npc_grid().clear(b, a));
        assert!(map.grid().clear(b, a));
    }

    #[test]
    fn terrain_support_uses_both_triangles() {
        let origin = Vec2::new(10., 20.);
        let size = Vec2::new(4., 2.);
        let normal = |heights: &[f32], x, z| Models::terrain_normal(heights, [2, 2], origin, size, Vec2::new(x, z));
        assert_eq!(normal(&[5.; 4], 14., 22.), Vec3::Y);
        let h = [0., 1., 4., 9.];
        for (x, z, slope) in [(11., 20.5, Vec3::new(-1., 1., 0.5)), (12., 21., Vec3::new(-1., 1., 0.5)),
                              (13., 21.5, Vec3::new(-2., 1., 2.5)), (14., 22., Vec3::new(-2., 1., 2.5))] {
            let n = normal(&h, x, z);
            assert!(n.distance(slope.normalize()) < 1e-6);
            assert_eq!(Models::default().support(Vec2::new(x, z), 3., n), (3., n));
        }
    }

    #[test]
    fn support_uses_same_floor_in_both_windings() {
        let p = Vec2::splat(0.25);
        let terrain = Vec3::new(0., 1., 1.).normalize();
        let mut models = Models::default();
        for reverse in [false, true] {
            let mut tri = [[0., 4., 0.], [1., 4.5, 0.], [0., 4., -1.]];
            if reverse { tri.swap(1, 2); }
            models.triangles.insert(Models::cell(Vec2::new(p.x, -p.y)), Bucket::ready(tri.to_vec()));
            models.decks.clear();
            assert_eq!(models.support(p, 0., terrain), (0., terrain));
            assert_eq!(models.support(p, 5., terrain), (5., terrain));
            models.decks.insert(IVec2::ZERO, 4.);
            let (y, n) = models.support(p, 0., terrain);
            assert_eq!(y, models.floor(p, 0.));
            assert!((y - 4.125).abs() < 1e-6);
            assert!(n.distance(Vec3::new(-0.5, 1., 0.).normalize()) < 1e-6);
            models.decks.insert(IVec2::ZERO, 7.);
            assert_eq!(models.support(p, 0., terrain), (7., Vec3::Y));
        }
    }

    #[test]
    fn compact_buckets_preserve_faces_and_moving_layers() {
        let quad = [[0., 0., 0.], [1., 0., 0.], [0., 0., -1.], [1., 0., 0.], [1., 0., -1.], [0., 0., -1.]];
        let cell = IVec2::ZERO;
        let mut layer = Models::default();
        let bucket = layer.walls.entry(cell).or_default();
        bucket.vertices.extend(quad);
        let ray = Ray3d::new(Vec3::new(0.25, 3., -0.5), Dir3::NEG_Y);
        let hit = bucket.hit(ray).unwrap();
        bucket.pack();
        assert_eq!(bucket.ids, [0, 1, 2, 1, 3, 2]);
        assert_eq!(hit.point, bucket.hit(ray).unwrap().point);
        let mut walls = Models::default();
        walls.add_layer(&layer).unwrap();
        walls.add_layer(&layer).unwrap();
        walls.remove_layer(&layer);
        assert_eq!(walls.walls[&cell].expanded().as_ref(), &quad);
        walls.remove_layer(&layer);
        assert!(walls.walls.is_empty());
    }

    #[test]
    fn thin_wall_and_overhead() {
        let shape = [4.0_f32, 0., -1., 4., 0., -3., 4., 2., -2.];
        let raw = shape.into_iter().flat_map(f32::to_le_bytes).collect::<Vec<_>>();
        let models = Models::read(&raw, &[], [16, 16]).unwrap();
        let p = Vec2::new(3.95, 2.);
        assert!(models.obstructed(p, Vec2::new(0.1, 0.), &|_| 0.));
        assert!(!models.obstructed(p, Vec2::new(0.1, 0.), &|_| -3.));
        assert!(!models.obstructed(p, Vec2::new(-0.1, 0.), &|_| 0.));
    }

    #[test]
    fn pick_uses_the_rendered_diagonal_and_world_origin() {
        let ground = Models::default();
        let at = |x, z: f32, dir, range| {
            ground.pick_ground(
                Ray3d::new(Vec3::new(x, 12., -z), dir), range,
                &[0., 0., 0., 8.], [2, 2], Vec2::new(10., 20.), Vec2::new(4., 2.),
            )
        };
        assert_eq!(at(11., 20.5, Dir3::NEG_Y, 12.), Some(Vec3::new(11., 0., -20.5)));
        assert_eq!(at(13., 21.5, Dir3::NEG_Y, 12.), Some(Vec3::new(13., 4., -21.5)));
        assert_eq!(at(14., 22., Dir3::NEG_Y, 4.), Some(Vec3::new(14., 8., -22.)));
        assert!(at(14., 22., Dir3::NEG_Y, 3.99).is_none());
        assert!(at(12., 21., Dir3::Y, 200.).is_none());
        assert!(at(14.01, 21., Dir3::NEG_Y, 200.).is_none());
    }

    #[test]
    fn pick_nearest_side_wall_from_both_directions() {
        let raw: Vec<_> = [16.0_f32, 4.].into_iter()
            .flat_map(|x| [x, 0., -3., x, 3., -4., x, 0., -5.])
            .flat_map(f32::to_le_bytes).collect();
        let ground = Models::read(&raw, &[], [48, 16]).unwrap();
        let at = |x, dir, range| {
            ground.pick_ground(
                Ray3d::new(Vec3::new(x, 1., -4.), dir), range,
                &[0.; 4], [2, 2], Vec2::ZERO, Vec2::new(24., 8.),
            )
        };
        assert_eq!(at(-1., Dir3::X, 200.).unwrap().x, 4.);
        assert_eq!(at(21., Dir3::NEG_X, 200.).unwrap().x, 16.);
        assert!(at(-1., Dir3::X, 4.99).is_none());
    }
}
