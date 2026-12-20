//! 从实际绘制的静态三角面建立镜头索引。门板仍使用原来的动态探针，
//! 不把水面、粒子、地表草簇和未引用的顶点当成墙。
use bevy::{mesh::VertexAttributeValues, prelude::*};

#[derive(Resource, Default)]
pub struct Sight {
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
    fn closest_eave_blocks_both_sides_and_misses_empty_corners() {
        let mut scene = Sight::default();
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
        let mut scene = Sight::default();
        scene.points = vec![Vec3::new(0.19, -1., 4.), Vec3::new(0.2, 0., 4.), Vec3::new(0.19, 1., 4.)];
        scene.faces.push([0, 1, 2]);
        scene.leaves.resize(scene.points.len(), false);
        scene.finish();
        assert!(scene.clearance(Vec3::ZERO, Vec3::Z * 6.) < 4.);
        assert_eq!(scene.clearance(Vec3::X, Vec3::X + Vec3::Z * 6.), 6.);
    }
}
