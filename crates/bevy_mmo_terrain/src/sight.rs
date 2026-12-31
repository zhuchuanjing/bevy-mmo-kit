//! 从实际绘制的静态三角面建立镜头索引。门板仍使用原来的动态探针，
//! 不把水面、粒子、地表草簇和未引用的顶点当成墙。
use crate::scenery::pages::Instance;
use std::{collections::HashMap, sync::Mutex};
use bevy::{mesh::VertexAttributeValues, prelude::*};

#[derive(Resource, Default)]
pub struct Sight {
    direct: Triangles,
    pieces: Vec<Piece>,
    tree: Vec<Node>,
    cache: Mutex<Nearby>,
}

struct Piece {
    lo: Vec3,
    hi: Vec3,
    leaf: bool,
    source: Instance,
}

#[derive(Default)]
struct Nearby {
    anchor: Option<Vec3>,
    ready: HashMap<usize, Triangles>,
}

#[derive(Default)]
struct Triangles {
    points: Vec<Vec3>,
    leaves: Vec<bool>,
    faces: Vec<[u32; 3]>,
    nodes: Vec<Node>,
}

struct Node {
    lo: Vec3,
    hi: Vec3,
    end: usize,
    faces: std::ops::Range<usize>,
}

impl Sight {
    pub fn include(&mut self, mesh: &Mesh, batch: &crate::scene::Batch, look: &crate::scene::Look) {
        self.direct.include(mesh, batch, look);
    }

    // 已有紧凑的世界坐标和共享拓扑。首帧只给每个物件登记一个精确包围盒。
    pub(crate) fn defer(&mut self, mesh: &Mesh, source: &Instance, leaf: bool) {
        let Some(VertexAttributeValues::Float32x3(points)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { unreachable!() };
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = -lo;
        for &point in points {
            let p = Vec3::from_array(point);
            lo = lo.min(p);
            hi = hi.max(p);
        }
        self.pieces.push(Piece { lo, hi, leaf, source: source.clone() });
    }

    pub(crate) fn spatial(&mut self, source: &Instance, leaf: bool) {
        let (lo, hi) = source.extent().unwrap();
        self.pieces.push(Piece { lo, hi, leaf, source: source.clone() });
    }

    pub fn finish(&mut self) {
        self.direct.finish();
        self.tree.clear();
        *self.cache.get_mut().unwrap() = Nearby::default();
        if !self.pieces.is_empty() {
            self.partition(0, self.pieces.len());
        }
    }

    fn partition(&mut self, start: usize, end: usize) {
        let rows = &mut self.pieces[start..end];
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = -lo;
        for part in rows.iter() {
            lo = lo.min(part.lo);
            hi = hi.max(part.hi);
        }
        let index = self.tree.len();
        self.tree.push(Node { lo, hi, end: 0, faces: start..end });
        if rows.len() > 8 {
            let axis = (hi - lo).max_position();
            let mid = rows.len() / 2;
            let key = |p: &Piece| p.lo[axis] + p.hi[axis];
            rows.select_nth_unstable_by(mid, |a, b| key(a).total_cmp(&key(b)));
            self.tree[index].faces = 0..0;
            self.partition(start, start + mid);
            self.partition(start + mid, end);
        }
        self.tree[index].end = self.tree.len();
    }

    /// 粗筛只排除不可能相交的物件，仍以原三角面和完整镜头通道判距。
    pub fn clearance(&self, center: Vec3, eye: Vec3) -> f32 {
        self.try_clearance(center, eye).expect("空间遮挡尚未就绪，请等待地物几何")
    }

    /// 空间页尚未装配时保留上一帧的已校验机位，不能把缺页视为无遮挡。
    pub fn try_clearance(&self, center: Vec3, eye: Vec3) -> Option<f32> {
        let mut result = self.direct.clearance(center, eye);
        if self.tree.is_empty() || result == 0. || center.distance_squared(eye) < 0.001 * 0.001 {
            return Some(result);
        }
        let distance = center.distance(eye);
        // 正交的左右和上下外扩量之和覆盖整个渐扩通道，留出浮点舍入余量。
        let margin = Vec3::splat(0.18 + 0.125 * distance);
        let lower = center.min(eye) - margin;
        let upper = center.max(eye) + margin;
        let misses = |lo: Vec3, hi: Vec3| hi.cmplt(lower).any() || lo.cmpgt(upper).any();
        let mut cache = self.cache.lock().unwrap();
        // 跟随目标跨区时丢弃远处的细索引。原始分块仍与渲染侧共享。
        if cache.anchor.is_none_or(|p| p.distance_squared(center) >= 16.*16.) {
            cache.ready.retain(|&id, _| {
                let piece = &self.pieces[id];
                center.clamp(piece.lo, piece.hi).distance_squared(center) <= 56.*56.
            });
            cache.anchor = Some(center);
        }
        let mut at = 0;
        while let Some(node) = self.tree.get(at) {
            if misses(node.lo, node.hi) {
                at = node.end;
                continue;
            }
            at += 1;
            for id in node.faces.clone() {
                let part = &self.pieces[id];
                if misses(part.lo, part.hi) { continue; }
                let local = match cache.ready.entry(id) {
                    std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::hash_map::Entry::Vacant(e) => {
                        let (points, indices) = part.source.world_geometry()?;
                        let mut local = Triangles {
                            leaves: vec![part.leaf; points.len()],
                            points: points.into_iter().map(Vec3::from_array).collect(),
                            faces: indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect(),
                            nodes: Vec::new(),
                        };
                        local.finish();
                        e.insert(local)
                    }
                };
                result = result.min(local.clearance(center, eye));
            }
        }
        Some(result)
    }
}

impl Triangles {
    /// 装载静态地物时复用已解码的网格。
    pub fn include(&mut self, mesh: &Mesh, batch: &crate::scene::Batch, look: &crate::scene::Look) {
        use crate::scene::Mode;
        let leaf = matches!(look.lighting, -1. | -2.) && batch.mode == Mode::Mask;
        if batch.gate.is_some() || batch.moving_gate.is_some() || !matches!(batch.mode, Mode::Opaque | Mode::Mask) {
            return;
        }
        let Some(VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { unreachable!() };
        let mut ids = vec![u32::MAX; p.len()];
        let mut indices = mesh.indices().unwrap().iter();
        while let (Some(i), Some(j), Some(k)) = (indices.next(), indices.next(), indices.next()) {
            self.faces.push([i, j, k].map(|i| {
                if ids[i] == u32::MAX {
                    ids[i] = self.points.len() as u32;
                    self.points.push(Vec3::from_array(p[i]));
                    self.leaves.push(leaf);
                }
                ids[i]
            }));
        }
    }

    /// 在场景装配结束时构建空间索引。
    pub fn finish(&mut self) {
        self.nodes.clear();
        if self.faces.is_empty() {
            return;
        }
        self.split(0, self.faces.len());
    }

    // 先序排列，未命中的整棵子树只需一次跳转。按最长轴中位数平分，叶子不复制三角面。
    fn split(&mut self, start: usize, end: usize) {
        let points = &self.points;
        let faces = &mut self.faces[start..end];
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = -lo;
        for &i in faces.iter().flatten() {
            let v = points[i as usize];
            lo = lo.min(v);
            hi = hi.max(v);
        }
        let index = self.nodes.len();
        self.nodes.push(Node { lo, hi, end: 0, faces: start..end });
        if faces.len() > 12 {
            let axis = (hi - lo).max_position();
            let mid = faces.len() / 2;
            let key = |f: &[u32; 3]| points[f[0] as usize][axis] + points[f[1] as usize][axis] + points[f[2] as usize][axis];
            faces.select_nth_unstable_by(mid, |a, b| key(a).total_cmp(&key(b)));
            self.nodes[index].faces = 0..0;
            self.split(start, start + mid);
            self.split(start + mid, end);
        }
        self.nodes[index].end = self.nodes.len();
    }

    /// 在注视点与镜头之间留出覆盖人物头肩和树枝风摆的通道，返回可用的镜头距离。
    /// 按屏幕两轴裁切三角形，双面处理叶片和从背面看到的屋檐。
    pub fn clearance(&self, center: Vec3, eye: Vec3) -> f32 {
        let delta = eye - center;
        let distance = delta.length();
        if distance < 0.001 {
            return distance;
        }
        let dir = delta / distance;
        let right = Vec3::Y.cross(dir).try_normalize().unwrap_or(Vec3::X);
        let up = dir.cross(right);
        let (x, y) = (0.06 + 0.055 * distance, 0.11 + 0.07 * distance);
        let margin = right.abs() * x + up.abs() * y;
        let mut limit = distance;
        let mut index = 0;
        while let Some(node) = self.nodes.get(index) {
            let end = center + dir * limit;
            if node.hi.cmplt(center.min(end) - margin).any() || node.lo.cmpgt(center.max(end) + margin).any() {
                index = node.end;
                continue;
            }
            index += 1;
            for face in &self.faces[node.faces.clone()] {
                let tri = face.map(|i| {
                    let v = self.points[i as usize] - center;
                    Vec3::new(v.dot(right), v.dot(up), v.dot(dir))
                });
                let lo = tri[0].min(tri[1]).min(tri[2]);
                let hi = tri[0].max(tri[1]).max(tri[2]);
                if lo.x > x || hi.x < -x || lo.y > y || hi.y < -y || lo.z > limit || hi.z <= 0. {
                    continue;
                }
                if let Some(depth) = clip(tri, x, y, distance) {
                    // 远端树冠阻挡远景，近处带透明孔洞的枝叶由视线推挤处理，
                    // 不让一整张半透明面片把镜头推到人物体内。
                    if self.leaves[face[0] as usize] && depth < 3.5 {
                        continue;
                    }
                    limit = limit.min(depth);
                }
            }
        }
        if limit < distance { (limit - 0.24).max(0.) } else { distance }
    }
}

fn clip(tri: [Vec3; 3], x: f32, y: f32, distance: f32) -> Option<f32> {
    // 三角形每裁切一个平面最多增加一个顶点。
    let mut polygon = [Vec3::ZERO; 8];
    polygon[..3].copy_from_slice(&tri);
    let mut count = 3;
    // 从角色体内到近裁面形成渐扩通道。跨过肩膀、未进入视线的道具不应把镜头挤入角色。
    for (axis, sign, bound, k) in [
        (0, 1., 0.06, (x - 0.06) / distance),
        (0, -1., 0.06, (x - 0.06) / distance),
        (1, 1., 0.11, (y - 0.11) / distance),
        (1, -1., 0.11, (y - 0.11) / distance),
        (2, -1., -0.18, 0.),
    ] {
        let mut previous = polygon[count - 1];
        let mut a = bound + k * previous.z - sign * previous[axis];
        let input = polygon;
        let mut n = 0;
        for &p in &input[..count] {
            let b = bound + k * p.z - sign * p[axis];
            if (a < 0.) != (b < 0.) {
                polygon[n] = previous.lerp(p, a / (a - b));
                n += 1;
            }
            if b >= 0. {
                polygon[n] = p;
                n += 1;
            }
            previous = p;
            a = b;
        }
        if n == 0 {
            return None;
        }
        count = n;
    }
    Some(polygon[..count].iter().map(|p| p.z).fold(f32::INFINITY, f32::min))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spatial_sight_shares_the_page_and_releases_it() {
        use crate::scenery::pages::{Reader, Pages};
        use sha2::{Sha256, Digest};
        let mut data = vec![0; 42];
        let mut geom = Vec::new();
        for n in [0u16,0,0, 2,0,0, 1,2,0, 0,1,2] { geom.extend(n.to_le_bytes()); }
        let mut bytes = b"MSP2".to_vec();
        for n in [1u32, 2, 1] { bytes.extend(n.to_le_bytes()); }
        for v in [&data, &geom] {
            bytes.extend(Sha256::digest(v));
            bytes.extend((v.len() as u32).to_le_bytes());
        }
        for n in [0u32, 3,0,0,0,0,20,3] { bytes.extend(n.to_le_bytes()); }
        for v in [-1f32, -1., 2., 1.] { bytes.extend(v.to_le_bytes()); }
        bytes.extend([0;56]);
        bytes.extend(1u32.to_le_bytes());
        let offset = bytes.len();
        bytes.extend(0u32.to_le_bytes());
        for x in [-1f32,-1.,2.,1.,1.,2.] { bytes.extend(x.to_le_bytes()); }
        let mut stream = Reader::new(&bytes, 1).unwrap();
        let (mesh, instance) = stream.read_part(3,3,true,true).unwrap();
        stream.finish().unwrap();
        assert!(mesh.is_none());
        let source = instance.unwrap();
        let mut sight = Sight::default();
        sight.spatial(&source, false);
        sight.finish();
        let view = || sight.try_clearance(Vec3::ZERO, Vec3::Z * 5.);
        assert!(view().is_none());
        let page = source.geometry_page().unwrap();
        page.validate(&geom).unwrap();
        data[0] = 1;
        assert!(source.page().validate(&data).is_err());
        data[0] = 0;
        let pages = Pages::from([(source.page(), data.into()), (page, geom.into())]);
        assert_eq!(source.mesh(&pages).count_vertices(), 3);
        assert!((view().unwrap() - 1.76).abs() < 0.0001);
        drop(pages);
        let far = Vec3::X * 100.;
        assert_eq!(sight.try_clearance(far, far + Vec3::Z * 5.), Some(5.));
        assert!(view().is_none());
        bytes[offset] = 1;
        assert!(Reader::new(&bytes, 1).unwrap().read_part(3,3,true,true).is_err());
    }

    #[test]
    fn lazy_sight_keeps_world_positions_and_evicts_after_teleport() {
        let mut bytes = b"MSP1".to_vec();
        for n in [32u32, 1, 1] { bytes.extend(n.to_le_bytes()); }
        bytes.extend([0; 32]);
        bytes.extend(42u32.to_le_bytes());
        bytes.extend(6u32.to_le_bytes());
        bytes.extend([0,0,1,0,2,0]);
        for i in 0..32 {
            for n in [3u32,0,0,0,1,20,3] { bytes.extend(n.to_le_bytes()); }
            for v in [i as f32 * 12. - 1., -1., 2., 1.] { bytes.extend(v.to_le_bytes()); }
            bytes.extend([0;56]);
            for n in [0u16,0,0, 2,0,0, 1,2,0] { bytes.extend(n.to_le_bytes()); }
        }
        let mut stream = crate::scenery::pages::Reader::new(&bytes, 32).unwrap();
        let mut scene = Sight::default();
        for i in 0..32 {
            let (mesh, row) = stream.read(3,3,true,true).unwrap();
            scene.defer(&mesh, &row.unwrap(), i == 1);
        }
        stream.finish().unwrap();
        scene.finish();
        assert!(scene.cache.lock().unwrap().ready.is_empty());
        for i in [0,1,31,0] {
            let p = Vec3::X * (12. * i as f32);
            let d = scene.clearance(p, p + Vec3::Z * 5.);
            assert!((d - if i == 1 { 5. } else { 1.76 }).abs() < 0.0001);
            assert_eq!(scene.cache.lock().unwrap().ready.len(), if i == 1 { 2 } else { 1 });
        }
    }

    #[test]
    fn closest_eave_blocks_both_sides_and_misses_empty_corners() {
        let mut scene = Triangles::default();
        // 故意逆序，与从玩家向外的方向相反。第一个节点跨过射线但三角面本身不相交。
        for z in (1..=32).rev() {
            let id = scene.points.len() as u32;
            let dz = z as f32;
            let triangle = if z <= 2 { [[-0.1, 2., dz], [2., -0.1, dz], [3., 2., dz]] } else { [[-1., -1., dz], [1., -1., dz], [0., 1., dz]] };
            scene.points.extend(triangle.map(Vec3::from_array));
            scene.faces.push([id, id + 1, id + 2]);
        }
        scene.leaves.resize(scene.points.len(), false);
        scene.finish();
        assert!((scene.clearance(Vec3::ZERO, Vec3::Z * 12.) - 2.76).abs() < 0.001);
        assert!((scene.clearance(Vec3::Z * 36., Vec3::ZERO) - 3.76).abs() < 0.001);
        assert_eq!(scene.clearance(Vec3::ZERO, Vec3::NEG_Z * 3.), 3.);
        assert_eq!(scene.clearance(Vec3::ZERO, Vec3::ZERO), 0.);
    }

    #[test]
    fn thin_post_hits_the_edge_of_the_camera_corridor() {
        let mut scene = Triangles::default();
        scene.points = vec![Vec3::new(0.19, -1., 4.), Vec3::new(0.2, 0., 4.), Vec3::new(0.19, 1., 4.)];
        scene.faces.push([0, 1, 2]);
        scene.leaves.resize(scene.points.len(), false);
        scene.finish();
        assert!(scene.clearance(Vec3::ZERO, Vec3::Z * 6.) < 4.);
        assert_eq!(scene.clearance(Vec3::X, Vec3::X + Vec3::Z * 6.), 6.);
    }
}
