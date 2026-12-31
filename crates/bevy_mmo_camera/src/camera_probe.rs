//! 镜头探针：按原版次序检测五条视线，命中三角面、胶囊体、动态门板或地形时取首个被挡位置。
//!
//! 碰撞层与角色行走的墙面、支撑面相互独立。地图的三角面、胶囊体和门板网格由游戏侧读取后交给这里，
//! 地形高度场和机关当前姿态通过 `HeightGrid` 与闭包传入，引擎不持有任何游戏的地图或机关类型。
use bevy::{platform::collections::HashMap, prelude::*};

/// 探针需要的地形高度场：规则网格，索引为 x * grid[1] + y，世界坐标 z 取反。
pub struct HeightGrid<'a> {
    pub heights: &'a [f32],
    pub grid: [usize; 2],
    pub origin: Vec2,
    /// 相邻两个网格点在世界中的间距。
    pub unit: Vec2,
}

#[derive(Resource, Default)]
pub struct Occluders {
    cells: HashMap<IVec2, Vec<Face>>,
    capsules: Vec<(Vec3, Vec3, f32)>,
    moving: Vec<CameraGate>,
}

// 静态面在装载时就算好两条边，仍只占三个向量。动态面按当前姿态计算。
#[derive(Clone, Copy)]
struct Face {
    a: Vec3,
    v: Vec3,
    w: Vec3,
}

impl Face {
    fn new([a, b, c]: [Vec3; 3]) -> Self {
        Self { a, v: b - a, w: c - a }
    }
}

struct CameraGate {
    object: i64,
    triangles: Vec<[Vec3; 3]>,
    center: Vec3,
    radius: f32,
}

impl CameraGate {
    fn intersect(&self, ray: &mut CameraRay, pose: &Transform) {
        let center = pose.transform_point(self.center);
        let to = center - ray.origin;
        let along = to.dot(ray.dir).clamp(0., ray.depth);
        let radius = self.radius * pose.scale.abs().max_element();
        if (to - ray.dir * along).length_squared() > radius * radius { return; }
        for &tri in &self.triangles {
            ray.triangle(Face::new(tri.map(|point| pose.transform_point(point))));
        }
    }
}

/// 每个机关保留自己的局部三角面，实例状态由调用方筛选。
#[derive(serde::Deserialize)]
pub struct GateCameraPack {
    pub meshes: Vec<(i64, Vec<[Vec3; 3]>)>,
}

impl Occluders {
    fn cell(p: Vec3) -> IVec2 {
        (p.xz() / 5.).floor().as_ivec2()
    }

    /// 读入地图的镜头碰撞网格：三角面数量、胶囊体数量，随后依次是 9 个和 7 个 f32 一组的记录。
    pub fn read(raw: &[u8]) -> Self {
        assert!(raw.len() >= 8, "camera.bin 缺少网格头，长度 {}", raw.len());
        let count = u32::from_le_bytes(raw[..4].try_into().unwrap());
        let capsules = u32::from_le_bytes(raw[4..8].try_into().unwrap());
        assert_eq!(raw.len() as u64, 8 + 36 * count as u64 + 28 * capsules as u64, "camera.bin 长度错误");
        let mut floats = raw[8..].chunks_exact(4).map(|v| f32::from_le_bytes(v.try_into().unwrap()));
        let point = |f: &mut dyn Iterator<Item = f32>| Vec3::from_array(std::array::from_fn(|_| f.next().unwrap()));
        let mut scene = Self::default();
        for _ in 0..count {
            let tri = std::array::from_fn(|_| point(&mut floats));
            let [a, b, c] = tri.map(Self::cell);
            let face = Face::new(tri);
            let min = a.min(b).min(c);
            let max = a.max(b).max(c);
            for x in min.x..=max.x {
                for y in min.y..=max.y {
                    scene.cells.entry(IVec2::new(x, y)).or_default().push(face);
                }
            }
        }
        for _ in 0..capsules {
            scene.capsules.push((point(&mut floats), point(&mut floats), floats.next().unwrap()));
        }
        scene
    }

    /// 读入会动的机关网格。`meshes` 按机关编号列出各自局部坐标下的三角面。
    pub fn read_gate_meshes(&mut self, raw: &[u8]) -> std::io::Result<()> {
        self.add_gate_meshes(serde_json::from_slice(raw)?)
    }

    /// 已解码的碰撞网格无需重新序列化。
    pub fn add_gate_meshes(&mut self, pack: GateCameraPack) -> std::io::Result<()> {
        let mut seen = std::collections::HashSet::new();
        for (object, triangles) in pack.meshes {
            if !seen.insert(object) || triangles.is_empty() || !triangles.iter().flatten().all(|v| v.is_finite()) {
                return Err(std::io::Error::other(format!("门板 {object} 镜头碰撞网格无效")));
            }
            let (min, max) = triangles.iter().flatten().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
                |(a,b), &v| (a.min(v), b.max(v)));
            self.moving.push(CameraGate { object, triangles, center: (min + max)*0.5, radius: min.distance(max)*0.5 });
        }
        Ok(())
    }

    /// 从角色位置看向期望镜头位置。`gates` 按机关编号给出当前姿态，没有机关时返回 `None`。
    pub fn eye(&self, origin: Vec3, eye: Vec3, terrain: &HeightGrid, gates: impl Fn(i64) -> Option<Transform>) -> Option<Vec3> {
        // 原版按次序检测，先命中的线段优先，不能在五条线上一起取最小距离。
        for offset in [Vec3::ZERO, Vec3::NEG_Y, Vec3::NEG_X, Vec3::X, Vec3::Y] {
            let end = eye + offset * 0.3;
            let mut ray = CameraRay::new(origin, end);
            let min = Self::cell(origin).min(Self::cell(end));
            let max = Self::cell(origin).max(Self::cell(end));
            for x in min.x..=max.x {
                for y in min.y..=max.y {
                    if let Some(faces) = self.cells.get(&IVec2::new(x, y)) {
                        for &face in faces {
                            ray.triangle(face);
                        }
                    }
                }
            }
            for &(a, b, radius) in &self.capsules {
                ray.capsule(a, b, radius);
            }
            for gate in &self.moving {
                if let Some(pose) = gates(gate.object) {
                    gate.intersect(&mut ray, &pose);
                }
            }
            ray.terrain(terrain);
            if ray.normal != Vec3::ZERO {
                return Some(origin + ray.dir * ray.depth + ray.normal * 0.3);
            }
        }
        None
    }
}

struct CameraRay {
    origin: Vec3,
    dir: Vec3,
    depth: f32,
    normal: Vec3,
}

impl CameraRay {
    fn new(origin: Vec3, end: Vec3) -> Self {
        let ray = end - origin;
        Self { origin, dir: ray.normalize(), depth: ray.length(), normal: Vec3::ZERO }
    }

    fn triangle(&mut self, Face { a, v, w }: Face) {
        let h = self.dir.cross(w);
        let det = v.dot(h);
        if det <= 1e-6 { return; }
        let s = self.origin - a;
        let u = s.dot(h);
        if !(0.0..=det).contains(&u) { return; }
        let q = s.cross(v);
        let t = self.dir.dot(q);
        if t < 0. || t + u > det { return; }
        let depth = w.dot(q) / det;
        if depth > 0. && depth <= self.depth {
            self.depth = depth;
            self.normal = v.cross(w).normalize();
        }
    }

    fn capsule(&mut self, a: Vec3, b: Vec3, radius: f32) {
        // 柱身和两端球面分别求入射交点，球心重合时退化为球。
        let arm = b - a;
        let axis = arm.normalize_or_zero();
        let start = self.origin - a;
        let r2 = radius * radius;
        let height = start.dot(axis);
        if (start - axis * height.clamp(0., arm.length())).length_squared() < r2 { return; }
        let radial = start - axis * height;
        let delta = self.dir - axis * self.dir.dot(axis);
        let m = delta.length_squared();
        let n = radial.dot(delta);
        let disc = n * n - m * (radial.length_squared() - r2);
        if m > 0. && disc >= 0. {
            let d = (-n - disc.sqrt()) / m;
            if d > 0. && d <= self.depth && (0.0..=arm.length()).contains(&(height + d * self.dir.dot(axis))) {
                self.depth = d;
                self.normal = (radial + delta * d).normalize();
            }
        }
        for center in [a, b] {
            let offset = self.origin - center;
            let v = self.dir.dot(offset);
            let disc = v * v - (offset.length_squared() - r2);
            if disc >= 0. {
                let d = -v - disc.sqrt();
                if d > 0. && d <= self.depth {
                    self.depth = d;
                    self.normal = (offset + self.dir * d).normalize();
                }
            }
        }
    }

    fn terrain(&mut self, grid: &HeightGrid) {
        let [nx, nz] = grid.grid;
        let unit = grid.unit;
        let cell = |p: Vec3| ((Vec2::new(p.x, -p.z) - grid.origin) / unit).floor().as_uvec2().min(UVec2::new((nx - 2) as u32, (nz - 2) as u32));
        let a = cell(self.origin);
        let end = self.origin + self.dir * self.depth;
        let b = cell(end);
        // 地形两个三角面都在四个顶点的高度范围内。留足浮点误差，擦边仍走原来的相交判定。
        let padding = 32. * f32::EPSILON * (1. + self.origin.y.abs() + self.depth);
        let low = self.origin.y.min(end.y) - padding;
        let high = self.origin.y.max(end.y) + padding;
        let at = |x: u32, y: u32| Vec3::new(grid.origin.x + x as f32 * unit.x, grid.heights[x as usize * nz + y as usize], -grid.origin.y - y as f32 * unit.y);
        for x in a.x.min(b.x)..=a.x.max(b.x) {
            for y in a.y.min(b.y)..=a.y.max(b.y) {
                let base = at(x, y);
                let right = at(x + 1, y);
                let up = at(x, y + 1);
                let corner = at(x + 1, y + 1);
                let heights = Vec4::new(base.y, right.y, up.y, corner.y);
                if heights.max_element() < low || heights.min_element() > high {
                    continue;
                }
                self.triangle(Face::new([base, right, up]));
                self.triangle(Face::new([corner, up, right]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 远在镜头下方的平地，用来隔离地图三角面与胶囊体的判定。
    fn flat() -> Vec<f32> {
        vec![0.; 64 * 64]
    }

    #[test]
    fn camera_uses_first_obstructed_probe_and_surface_normal() {
        let heights = flat();
        let grid = HeightGrid { heights: &heights, grid: [64, 64], origin: Vec2::ZERO, unit: Vec2::ONE };
        let origin = Vec3::new(10., 800., -10.);
        let target = origin + 8. * Vec3::Z;
        let tri = |z, top| [
            origin + Vec3::new(-1., -1., z),
            origin + Vec3::new(0., top, z),
            origin + Vec3::new(1., -1., z),
        ];
        let mut raw = [1u32, 0].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>();
        let bytes = |face: [Vec3; 3]| face.into_iter().flat_map(|v| v.to_array()).flat_map(f32::to_le_bytes);
        raw.extend(bytes(tri(3., -0.09)));
        let solids = Occluders::read(&raw);
        // 中心线畅通时，下探射线命中矮墙，沿墙面法线退 0.3 米。
        let lower = solids.eye(origin, target, &grid, |_| None).unwrap();
        assert!(lower.abs_diff_eq(origin + Vec3::new(0., -0.1125, 2.7), 0.0001));
        raw[0] = 2;
        raw.extend(bytes(tri(6., 1.)));
        let solids = Occluders::read(&raw);
        let center = solids.eye(origin, target, &grid, |_| None).unwrap();
        assert!(center.abs_diff_eq(origin + 5.7 * Vec3::Z, 0.0001));
        assert!(solids.eye(target, origin, &grid, |_| None).is_none());
    }

    #[test]
    fn capsule_wall_cap_and_interior() {
        let hit = |from, to| {
            let mut ray = CameraRay::new(from, to);
            ray.capsule(-Vec3::Y, Vec3::Y, 0.5);
            (ray.depth, ray.normal)
        };
        assert_eq!(hit(3. * Vec3::X, Vec3::ZERO), (2.5, Vec3::X));
        assert_eq!(hit(3. * Vec3::Y, Vec3::ZERO), (1.5, Vec3::Y));
        assert_eq!(hit(Vec3::ZERO, 3. * Vec3::Y), (3., Vec3::ZERO));
    }

    #[test]
    fn terrain_follows_the_height_grid_and_keeps_clear_rays() {
        let side = 16;
        let mut heights = vec![0.; side * side];
        // 第 10 列抬高 2 米，其余保持平地。
        for y in 0..side {
            heights[10 * side + y] = 2.;
        }
        let grid = HeightGrid { heights: &heights, grid: [side, side], origin: Vec2::ZERO, unit: Vec2::ONE };
        let solids = Occluders::default();
        let origin = Vec3::new(7.3, 1., -8.5);
        // 水平视线撞上抬高的那一列，命中两米高的坡面中点后沿法线退 0.3 米。
        let wall = solids.eye(origin, origin + Vec3::X * 6., &grid, |_| None).unwrap();
        assert!(wall.abs_diff_eq(Vec3::new(9.5, 1., -8.5) + Vec3::new(-2., 1., 0.).normalize() * 0.3, 0.0001), "坡面停点 {wall}");
        // 高过坡顶的视线不被挡，向下看则落在地面。
        assert!(solids.eye(origin + Vec3::Y * 2., origin + Vec3::Y * 2. + Vec3::X * 6., &grid, |_| None).is_none());
        let floor = solids.eye(Vec3::new(8.3, 1., -8.5), Vec3::new(8.3, -3., -8.5), &grid, |_| None).unwrap();
        assert!(floor.abs_diff_eq(Vec3::new(8.3, 0.3, -8.5), 0.0001), "地面停点 {floor}");
    }

    #[test]
    fn terrain_matches_all_faces_on_edges_and_slopes() {
        // 非正方形网格、负坐标和不同轴步长。穷举所有面，不做格子或高度剔除。
        let heights = [0., 1., 0., 2., 0., 1., -1., 0., 1., 2., -1., 0.];
        let grid = HeightGrid {
            heights: &heights,
            grid: [4, 3],
            origin: Vec2::new(-2., -1.),
            unit: Vec2::new(0.5, 1.5),
        };
        let at = |x: usize, z: usize| {
            Vec3::new(-2. + x as f32 * 0.5, heights[x * 3 + z], 1. - z as f32 * 1.5)
        };
        for (origin, end) in [
            (Vec3::new(-1.75, 3., 0.25), Vec3::new(-1.75, 1.5, 0.25)),
            (Vec3::new(-1.99, 0.5, 0.99), Vec3::new(-0.51, 0.5, -1.99)),
            (Vec3::new(-0.51, 3., -1.99), Vec3::new(-1.99, -2., 0.99)),
            (Vec3::new(-2., 2.001, 1.), Vec3::new(-0.5, 2.001, -2.)),
            (Vec3::new(-2., -2., 1.), Vec3::new(-0.5, -1.001, -2.)),
        ] {
            let mut expected = CameraRay::new(origin, end);
            for x in 0..3 {
                for z in 0..2 {
                    let right = at(x + 1, z);
                    let up = at(x, z + 1);
                    expected.triangle(Face::new([at(x, z), right, up]));
                    expected.triangle(Face::new([at(x + 1, z + 1), up, right]));
                }
            }
            let mut ray = CameraRay::new(origin, end);
            ray.terrain(&grid);
            assert_eq!((ray.depth, ray.normal), (expected.depth, expected.normal));
        }
    }

    #[test]
    fn moving_gate_uses_the_pose_given_by_the_game() {
        let mut solids = Occluders::default();
        // 门板局部坐标下朝 -Z 的一个三角面：网格按机关编号列出三角面，每个三角面三个顶点。
        let pack = serde_json::json!({
            "meshes": [[7, [[[0., 0., 0.], [0., 2., 0.], [2., 0., 0.]]]]]
        });
        solids.read_gate_meshes(pack.to_string().as_bytes()).unwrap();
        let heights = flat();
        let grid = HeightGrid { heights: &heights, grid: [64, 64], origin: Vec2::ZERO, unit: Vec2::ONE };
        let origin = Vec3::new(0.5, 800.5, -5.);
        let eye = origin + 8. * Vec3::Z;
        // 门板转到视线一侧时挡镜头，转开后或没有姿态时不挡。
        let blocked = solids.eye(origin, eye, &grid, |_| Some(Transform::from_xyz(0., 800., -1.))).unwrap();
        assert!(blocked.abs_diff_eq(Vec3::new(0.5, 800.5, -1.3), 0.0001), "门板前停点 {blocked}");
        assert!(solids.eye(origin, eye, &grid, |_| Some(Transform::from_xyz(50., 800., -1.))).is_none());
        assert!(solids.eye(origin, eye, &grid, |_| None).is_none());
    }
}
