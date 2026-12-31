//! 粒子的出生采样和匀力阻尼。调用方决定时钟、种子和所在坐标系。
use super::Seed;
use bevy::prelude::*;
use serde::Deserialize;

impl Seed {
    /// 球面均匀方向。固定消耗两个随机数。
    pub fn direction(&mut self) -> Vec3 {
        let z = self.unit() * 2. - 1.;
        let xy = Vec2::from_angle(self.unit() * std::f32::consts::TAU) * (1. - z * z).sqrt();
        xy.extend(z)
    }

    /// 等概率选面，再按面积采样。vertex 接收展平的三角形角点序号。
    /// 保留先取边内插值、再开方的随机顺序，和按面积分布表选面不同。
    pub fn uniform_face(&mut self, count: usize, vertex: impl Fn(usize) -> Vec3) -> Vec3 {
        assert!(count > 0);
        let i = (self.unit() * count as f32) as usize * 3;
        vertex(i).lerp(vertex(i + 1).lerp(vertex(i + 2), self.unit()), self.unit().sqrt())
    }

    /// 均匀采样单个三角形。位置和法线应复用同一份重心坐标。
    pub fn triangle(&mut self) -> impl Fn([Vec3; 3]) -> Vec3 + use<> {
        let u = self.unit().sqrt();
        let v = u * self.unit();
        move |[a, b, c]| a * (1. - u) + b * (u - v) + c * v
    }

    pub fn vertex(&mut self, positions: &[Vec3], normals: &[Vec3]) -> (Vec3, Vec3) {
        let i = (self.unit() * positions.len() as f32) as usize;
        (positions[i], normals[i].normalize_or_zero())
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Source {
    Triangles { vertices: Vec<[Vec3; 3]>, normals: Vec<[Vec3; 3]>, cdf: Vec<f32> },
    Vertices { vertices: Vec<Vec3>, vertex_normals: Vec<Vec3> },
}

/// 顶点或带累计面积的面片。反序列化时检查一次，粒子出生时直接采样。
#[derive(Deserialize)]
#[serde(try_from = "Source")]
pub struct EmissionMesh(Source);

impl TryFrom<Source> for EmissionMesh {
    type Error = &'static str;

    fn try_from(source: Source) -> Result<Self, Self::Error> {
        match &source {
            Source::Triangles { vertices, normals, cdf } => {
                if cdf.len() != vertices.len() || cdf.len() != normals.len() || cdf.last() != Some(&1.) || !cdf.is_sorted() || cdf.iter().any(|&v| !(0. ..=1.).contains(&v)) {
                    return Err("发射网格三角形、法线和累计面积不匹配");
                }
            }
            Source::Vertices { vertices, vertex_normals } => {
                if vertices.is_empty() || vertices.len() != vertex_normals.len() {
                    return Err("发射网格顶点和法线不匹配");
                }
            }
        }
        Ok(Self(source))
    }
}

impl EmissionMesh {
    pub fn sample(&self, seed: &mut Seed) -> (Vec3, Vec3) {
        match &self.0 {
            Source::Triangles { vertices, normals, cdf } => {
                let sample = seed.unit();
                let i = cdf.partition_point(|&v| v <= sample);
                let interpolate = seed.triangle();
                (interpolate(vertices[i]), interpolate(normals[i]).normalize_or_zero())
            }
            Source::Vertices { vertices, vertex_normals } => seed.vertex(vertices, vertex_normals),
        }
    }
}

/// 每秒速度保留倍数的自然对数，每个发射器只需求一次。
#[derive(Clone, Copy)]
pub struct Damping(f32);

impl Damping {
    /// 输入有限正数。1 表示无阻尼。
    pub fn new(retention: f32) -> Self {
        Self(if retention == 1. { 0. } else { retention.ln() })
    }

    /// 分别乘以初速度和恒定加速度，得到各自对位移的贡献。
    #[inline]
    pub fn travel(self, age: f32) -> (f32, f32) {
        if self.0 == 0. {
            (age, 0.5 * age * age)
        } else {
            let dt = (self.0 * age).exp_m1() / self.0;
            (dt, (dt - age) / self.0)
        }
    }

    /// 需要按当前速度拉伸面片时，同时给出瞬时速度。
    #[inline]
    pub fn motion(self, age: f32, origin: Vec3, velocity: Vec3, force: Vec3) -> (Vec3, Vec3) {
        let (dt, acc) = self.travel(age);
        let derivative = if self.0 == 0. { force } else { velocity * self.0 + force };
        (origin + velocity * dt + force * acc, velocity + derivative * dt)
    }
}

/// 五个等距 RGBA8 色标，逐通道插值后再归一化。
pub fn sample_ramp(ramp: &[[u8; 4]; 5], phase: f32) -> [f32; 4] {
    let f = phase.clamp(0., 1.) * 4.;
    let j = (f as usize).min(3);
    std::array::from_fn(|k| (ramp[j][k] as f32).lerp(ramp[j + 1][k] as f32, f - j as f32) / 255.)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mesh_preserves_selection_interpolation_and_random_order() {
        let points = [Vec3::X, Vec3::Y, Vec3::Z];
        let zero = [Vec3::ZERO; 3];
        let mesh: EmissionMesh = serde_json::from_value(json!({
            "vertices": [zero, points], "normals": [zero, points],
            "cdf": [Seed(7).unit(), 1.]
        }))
        .unwrap();
        let mut seed = Seed(7);
        let mut expected = Seed(7);
        expected.unit();
        let u = expected.unit().sqrt();
        let v = u * expected.unit();
        let p = Vec3::new(1. - u, u - v, v);
        assert_eq!(mesh.sample(&mut seed), (p, p.normalize_or_zero()));
        assert_eq!(seed.0, expected.0);
        let mesh: EmissionMesh = serde_json::from_value(json!({
            "vertices": points, "vertex_normals": [Vec3::ZERO, Vec3::X * 3., Vec3::Y * 2.]
        }))
        .unwrap();
        let i = (expected.unit() * 3.) as usize;
        assert_eq!(mesh.sample(&mut seed), (points[i], [Vec3::ZERO, Vec3::X, Vec3::Y][i]));
        assert_eq!(seed.0, expected.0);
    }

    #[test]
    fn rejects_invalid_emission_arrays_at_load() {
        let zero = [Vec3::ZERO; 3];
        for raw in [
            json!({"vertices":[],"vertex_normals":[]}),
            json!({"vertices":[Vec3::X],"vertex_normals":[]}),
            json!({"vertices":[zero],"normals":[zero],"cdf":[0.5]}),
            json!({"vertices":[zero,zero,zero],"normals":[zero,zero,zero],"cdf":[0.7,0.5,1.]}),
        ] {
            assert!(serde_json::from_value::<EmissionMesh>(raw).is_err());
        }
    }

    #[test]
    fn uniform_faces_and_color_keys_preserve_sample_order() {
        let mut seed = Seed(9);
        let mut state = 9u32;
        let mut random = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 8) as f32 / 16777216.
        };
        let vertex = |i: usize| Vec3::new(i as f32, (i % 3) as f32, (i % 2) as f32);
        for _ in 0..256 {
            let i = (random() * 12.) as usize * 3;
            let p = vertex(i).lerp(vertex(i + 1).lerp(vertex(i + 2), random()), random().sqrt());
            assert_eq!(seed.uniform_face(12, vertex), p);
            assert_eq!(seed.xyz(), 2. * Vec3::new(random(), random(), random()) - Vec3::ONE);
        }
        let ramp = [[0; 4], [10, 20, 30, 40], [50; 4], [30; 4], [255; 4]];
        assert_eq!(sample_ramp(&ramp, 0.125), [5., 10., 15., 20.].map(|v| v / 255.));
        assert_eq!(sample_ramp(&ramp, 1.), [1.; 4]);
    }

    #[test]
    fn damped_and_ballistic_motion_keep_operation_order() {
        let (p, v, f) = (Vec3::splat(1.23), Vec3::new(-0.12, 2., 9.), Vec3::new(1., -9.8, 6.));
        for rate in [0.0001f32, 0.5, 0.999999, 1., 1.00001, 2.] {
            for age in [0., 0.001, 0.1, 1.5] {
                let expected = if rate == 1. {
                    (p + v * age + f * (0.5 * age * age), v + f * age)
                } else {
                    let k = rate.ln();
                    let dt = (k * age).exp_m1() / k;
                    (p + v * dt + f * ((dt - age) / k), v + (v * k + f) * dt)
                };
                assert_eq!(Damping::new(rate).motion(age, p, v, f), expected);
            }
        }
    }
}
