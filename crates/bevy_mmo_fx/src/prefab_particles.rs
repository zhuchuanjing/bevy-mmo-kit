//! 预制体节点的网格发射、形状发射与生命周期曲线。每个实例独立计时，绘制共享贴图。
use bevy_mmo_core::curve::{Key, PropertyKey, property, sample, validate_property};
use crate::prefab::{PlaybackTime, Surface};
use crate::prefab_glass::Glass;
use crate::prefab_glow::Glow;
use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::NoFrustumCulling,
    light::NotShadowCaster,
    math::Affine3A,
    mesh::{Indices, PrimitiveTopology},
    platform::time::Instant,
    prelude::*,
};
use serde::Deserialize;
use std::{collections::HashMap, sync::Arc};

#[derive(Deserialize)]
#[serde(untagged)]
enum Origin {
    Triangles { vertices: Vec<[Vec3; 3]>, normals: Vec<[Vec3; 3]>, cdf: Vec<f32> },
    Vertices { vertices: Vec<Vec3>, vertex_normals: Vec<Vec3> },
}

impl Origin {
    fn valid(&self) -> bool {
        match self {
            Self::Triangles { vertices, normals, cdf } => cdf.len() == vertices.len() && cdf.len() == normals.len() && cdf.last() == Some(&1.),
            Self::Vertices { vertices, vertex_normals } => !vertices.is_empty() && vertices.len() == vertex_normals.len(),
        }
    }

    fn sample(&self, rng: &mut Seed) -> (Vec3, Vec3) {
        match self {
            Self::Triangles { vertices, normals, cdf } => {
                let sample = rng.next();
                let i = cdf.partition_point(|&v| v <= sample);
                let u = rng.next().sqrt();
                let v = u * rng.next();
                let point = |[a, b, c]: [Vec3; 3]| a * (1. - u) + b * (u - v) + c * v;
                (point(vertices[i]), point(normals[i]).normalize_or_zero())
            }
            Self::Vertices { vertices, vertex_normals } => {
                let i = (rng.next() * vertices.len() as f32) as usize;
                (vertices[i], vertex_normals[i].normalize_or_zero())
            }
        }
    }
}

#[derive(Deserialize)]
struct Emitter {
    node: usize,
    mode: u32,
    material: Surface,
    rate: [f32; 2],
    life: [f32; 2],
    size: [f32; 2],
    rotation: [f32; 2],
    spin: [f32; 2],
    speed: [f32; 2],
    length: f32,
    stretch: f32,
    colors: Vec<(f32, Vec4)>,
    mesh: Option<Origin>,
    #[serde(default)]
    velocity: Vec3,
    #[serde(default)]
    turbulence: Vec3,
    #[serde(default)]
    force: Vec3,
    #[serde(default)]
    world: bool,
    #[serde(default)]
    inherit: f32,
    #[serde(default)]
    growth: f32,
    #[serde(default = "unit_damping")]
    damping: f32,
    #[serde(default)]
    shape: i32,
    #[serde(default)]
    radius: f32,
    #[serde(rename = "box", default)]
    extent: Vec3,
    #[serde(default)]
    limit: usize,
    #[serde(default)]
    alpha: Vec<(f32, f32)>,
    #[serde(default)]
    scale: Vec<Key<1>>,
    #[serde(default)]
    frame: Vec<Key<1>>,
    tiles: Option<UVec2>,
    legacy: Option<LegacyEmitter>,
}

#[derive(Deserialize)]
struct LegacyEmitter {
    enabled: bool,
    #[serde(default)]
    emitting: Option<bool>,
    #[serde(rename = "m_Emit", default)]
    emission: Vec<PropertyKey>,
    #[serde(default)]
    period: Option<f32>,
    #[serde(rename = "m_Enabled", default)]
    visibility: Vec<PropertyKey>,
    #[serde(rename = "minEmission")]
    min_rate: Vec<PropertyKey>,
    #[serde(rename = "maxEmission")]
    max_rate: Vec<PropertyKey>,
    radius: Vec3,
    min_range: f32,
    jitter: Vec3,
    #[serde(default)]
    tangent: Vec3,
    #[serde(default)]
    local_orbit: Vec3,
    cycles: f32,
}

#[derive(Deserialize)]
pub struct Sources {
    emitters: Vec<Emitter>,
}

fn unit_damping() -> f32 { 1. }

enum Look {
    Glow(Handle<Glow>),
    Glass(Handle<Glass>),
}

pub struct Clouds(Vec<(Arc<Emitter>, Look)>);

impl Sources {
    pub fn prepare(self, count: usize, assets: &mut Assets<Glow>, images: &HashMap<u32, (Handle<Image>, Handle<Image>)>) -> Result<Clouds, String> {
        self.prepare_with_glass(count, assets, images, |_| Err("粒子缺少折射资源".into()))
    }

    pub fn prepare_with_glass(self, count: usize, assets: &mut Assets<Glow>, images: &HashMap<u32, (Handle<Image>, Handle<Image>)>,
                              mut glass: impl FnMut(&Surface) -> Result<Handle<Glass>, String>) -> Result<Clouds, String> {
        let mut emitters = Vec::new();
        for src in self.emitters {
            let m = &src.material;
            if src.node >= count
                || src.colors.is_empty()
                || src.legacy.is_none() && src.rate[0] <= 0.
                || src.life[0] <= 0.
                || !src.damping.is_finite() || src.damping <= 0.
                || src.mode > 4
                || src
                    .mesh
                    .as_ref()
                    .is_some_and(|mesh| !mesh.valid())
                || src.mesh.is_none() && !matches!(src.shape, -1 | 2 | 5)
            {
                return Err(format!("粒子节点 {} 形状、网格或发射参数错误", src.node));
            }
            if m.shader == "XYGlass" {
                let handle = glass(m)?;
                emitters.push((Arc::new(src), Look::Glass(handle)));
                continue;
            }
            bevy_mmo_core::curve::validate(&src.scale, 1.)?;
            bevy_mmo_core::curve::validate(&src.frame, 1.)?;
            if let Some(legacy) = &src.legacy {
                for curve in [&legacy.visibility, &legacy.emission, &legacy.min_rate, &legacy.max_rate] {
                    validate_property(curve)?;
                }
                if !legacy.radius.is_finite() || legacy.radius.min_element() < 0.
                    || !(0. ..1.).contains(&legacy.min_range) || !legacy.jitter.is_finite() || !legacy.tangent.is_finite()
                    || !legacy.local_orbit.is_finite()
                    || !legacy.cycles.is_finite() || legacy.cycles <= 0. || src.tiles.is_none_or(|v| v.min_element() == 0)
                    || legacy.period.is_some_and(|period| !period.is_finite() || period <= 0.)
                {
                    return Err(format!("原椭球发射器 {} 参数错误", src.node));
                }
            }
            let (image, mask) = images.get(&m.texture).ok_or_else(|| format!("粒子缺少纹理 {}", m.texture))?;
            let alpha = match m.shader.as_str() {
                "GlowEffectA_Alpha" => 1.,
                "GlowEffectA_Add" | "GlowEffectA_Add_After" | "GlowEffectB" => 0.,
                _ => return Err(format!("未知粒子材质 {}", m.shader)),
            };
            let handle =
                assets.add(Glow {
                    image: image.clone(), mask: mask.clone(), tint: m.tint.ok_or("粒子没有颜色")?, adjustment: Vec4::new(m.gain, m.contrast, alpha, 0.), st: m.st
                });
            emitters.push((Arc::new(src), Look::Glow(handle)));
        }
        Ok(Clouds(emitters))
    }
}

impl Clouds {
    pub fn spawn(&self, cmd: &mut Commands, nodes: &[Entity]) {
        self.spawn_at(cmd, nodes, None);
    }

    pub fn spawn_at(&self, cmd: &mut Commands, nodes: &[Entity], started: Option<Instant>) {
        for (src, material) in &self.0 {
            let owner = nodes[src.node];
            let seed = Seed(owner.to_bits() as u32 ^ 0x32a5_b2b7);
            let mut entity = cmd.spawn((
                ChildOf(owner),
                Cloud { source: src.clone(), seed, particles: Vec::new(), delay: 0., last: None, time: PlaybackTime::new(started) },
                Mesh3d::default(),
                NoFrustumCulling,
                NotShadowCaster,
                Visibility::Hidden,
            ));
            match material {
                Look::Glow(material) => { entity.insert(MeshMaterial3d(material.clone())); }
                Look::Glass(material) => { entity.insert(MeshMaterial3d(material.clone())); }
            }
        }
    }
}

#[derive(Component)]
pub struct Cloud {
    source: Arc<Emitter>,
    particles: Vec<Particle>,
    seed: Seed,
    delay: f32,
    last: Option<Vec3>,
    time: PlaybackTime,
}

struct Particle {
    origin: Vec3,
    velocity: Vec3,
    force: Vec3,
    size: f32,
    angle: f32,
    spin: f32,
    life: f32,
    age: f32,
}
struct Seed(u32);
impl Seed {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 8) as f32 / 16777216.
    }
    fn range(&mut self, [lo, hi]: [f32; 2]) -> f32 {
        lo + (hi - lo) * self.next()
    }
    fn xyz(&mut self) -> Vec3 {
        Vec3::new(self.next(), self.next(), self.next()) * 2. - Vec3::ONE
    }
}

impl Emitter {
    fn rate_at(&self, elapsed: f32) -> [f32; 2] {
        self.legacy.as_ref().map_or(self.rate, |old| {
            let time = old.period.map_or(elapsed, |period| elapsed.rem_euclid(period));
            if property(&old.emission, time, if old.emitting.unwrap_or(true) { 1. } else { 0. }) < 0.5 {
                return [0.; 2];
            }
            let low = property(&old.min_rate, time, self.rate[0]).max(0.);
            [low, property(&old.max_rate, time, self.rate[1]).max(low)]
        })
    }

    fn birth(&self, rng: &mut Seed, frame: Affine3A, motion: Vec3, age: f32) -> Particle {
        let (mut p, dir) = if let Some(old) = &self.legacy {
            let mut q = rng.xyz();
            while q.length_squared() > 1. || q.length_squared() < old.min_range.powi(2) {
                q = rng.xyz();
            }
            (q * old.radius, Vec3::ZERO)
        } else if let Some(mesh) = &self.mesh {
            mesh.sample(rng)
        } else {
            match self.shape {
                5 => (rng.xyz() * self.extent * 0.5, Vec3::Z),
                2 => {
                    let z = rng.next();
                    let xy = Vec2::from_angle(rng.next() * std::f32::consts::TAU) * (1. - z * z).sqrt();
                    let n = xy.extend(z);
                    (n * self.radius * rng.next().cbrt(), n)
                }
                _ => (Vec3::ZERO, Vec3::Z),
            }
        };
        let mut velocity = self.velocity + dir * rng.range(self.speed);
        if let Some(old) = &self.legacy && old.tangent != Vec3::ZERO {
            let radius = old.radius.max(Vec3::splat(f32::EPSILON));
            let normal = (p / (radius * radius)).normalize_or_zero();
            velocity += old.tangent - normal * old.tangent.dot(normal);
        }
        if self.world {
            p = frame.transform_point3(p) - motion * age;
            velocity = frame.transform_vector3(velocity).normalize_or_zero() * velocity.length() + motion * self.inherit;
        }
        if let Some(old) = &self.legacy {
            velocity += rng.xyz() * old.jitter;
        }
        Particle {
            origin: p,
            velocity,
            force: self.force + rng.xyz() * self.turbulence,
            size: rng.range(self.size),
            angle: rng.range(self.rotation),
            spin: rng.range(self.spin),
            life: rng.range(self.life),
            age,
        }
    }
}

fn blend<T: Copy + std::ops::Add<Output = T> + std::ops::Mul<f32, Output = T>>(keys: &[(f32, T)], t: f32) -> T {
    let i = keys.partition_point(|p| p.0 <= t);
    if i == 0 {
        return keys[0].1;
    }
    let (lo, a) = keys[i - 1];
    let Some(&(hi, b)) = keys.get(i) else { return a };
    let weight = (t - lo) / (hi - lo);
    a * (1. - weight) + b * weight
}

pub fn animate<C: Component>(
    time: Res<Time>,
    camera: Single<&GlobalTransform, With<C>>,
    mut query: Query<(&GlobalTransform, &mut Cloud, &mut Mesh3d, &mut Visibility)>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let right = *camera.right();
    let up = *camera.up();
    for (global, cloud, mut handle, mut visibility) in &mut query {
        let Cloud { source: src, particles, seed, delay, last, time: playback } = cloud.into_inner();
        let dt = playback.advance(time.delta_secs_f64()) as f32;
        let elapsed = playback.elapsed as f32;
        let frame = global.affine();
        let inv = frame.inverse();
        let now = global.translation();
        let motion = (now - last.replace(now).unwrap_or(now)) / dt.max(1e-6);
        particles.retain_mut(|p| {
            p.age += dt;
            p.age < p.life
        });
        *delay -= dt;
        while *delay < 0. {
            let age = -*delay;
            let rate = src.rate_at((elapsed - age).max(0.));
            if rate[1] == 0. {
                *delay = 0.;
                break;
            }
            if src.limit == 0 || particles.len() < src.limit {
                let p = src.birth(seed, frame, motion, age);
                if p.age < p.life {
                    particles.push(p)
                }
            }
            let rate = seed.range(rate);
            *delay = if rate > 0. { *delay + rate.recip() } else { 0. };
        }
        if particles.is_empty() || src.legacy.as_ref().is_some_and(|old| {
            let time = old.period.map_or(elapsed, |period| elapsed.rem_euclid(period));
            property(&old.visibility, time, if old.enabled { 1. } else { 0. }) < 0.5
        }) {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        }
        let mut positions = Vec::with_capacity(4 * particles.len());
        let mut colors = Vec::with_capacity(4 * particles.len());
        let mut uv = Vec::with_capacity(4 * particles.len());
        let mut indices = Vec::with_capacity(6 * particles.len());
        for p in particles.iter() {
            let t = p.age / p.life;
            let (travel, acceleration) = if src.damping == 1. {
                (p.age, 0.5 * p.age * p.age)
            } else {
                let decay = src.damping.ln();
                let travel = (decay * p.age).exp_m1() / decay;
                (travel, (travel - p.age) / decay)
            };
            let local = p.origin + p.velocity * travel + p.force * acceleration;
            let center = if let Some(legacy) = &src.legacy && legacy.local_orbit != Vec3::ZERO {
                if src.world {
                    now + Quat::from_scaled_axis(global.rotation() * legacy.local_orbit * p.age) * (local - now)
                } else {
                    frame.transform_point3(Quat::from_scaled_axis(legacy.local_orbit * p.age) * local)
                }
            } else if src.world { local } else { frame.transform_point3(local) };
            let size = if src.legacy.is_some() {
                // ParticleAnimator.sizeGrow 在旧发射器里为每秒相对倍率。
                let multiplier = if src.growth >= 0. { 1. + src.growth } else { -src.growth };
                p.size * multiplier.powf(p.age)
            } else if src.scale.is_empty() { (p.size + src.growth * p.age).max(0.) } else { p.size * sample(&src.scale, t)[0] };
            let mut color = blend(&src.colors, t);
            if !src.alpha.is_empty() {
                color.w = blend(&src.alpha, t)
            }
            let mut u = up;
            let mut r = right;
            if (src.mesh.is_some() && src.mode == 4) || (src.mesh.is_none() && src.mode == 2) {
                r = Vec3::X;
                u = Vec3::NEG_Z;
            } else if (src.mesh.is_some() && src.mode == 3) || (src.mesh.is_none() && src.mode == 1) {
                let vel = frame.transform_vector3(p.velocity);
                let axis = vel.normalize_or_zero();
                if axis != Vec3::ZERO {
                    r = camera.forward().cross(axis).normalize_or_zero();
                    u = axis * (src.length + src.stretch * vel.length());
                }
            } else if src.legacy.is_some() && src.mesh.is_none() && src.mode == 3 {
                r = Vec3::Y.cross(camera.translation() - center).normalize_or_zero();
                u = Vec3::Y;
            }
            let (sin, cos) = (p.angle + p.spin * p.age).sin_cos();
            let (r, u) = ((r * cos + u * sin) * size * 0.5, (u * cos - r * sin) * size * 0.5);
            let idx = positions.len() as u32;
            positions.extend([center - r - u, center + r - u, center + r + u, center - r + u].map(|point| inv.transform_point3(point).to_array()));
            let grid = src.tiles.unwrap_or(UVec2::ONE);
            let total = grid.x * grid.y;
            let phase = if let Some(old) = &src.legacy {
                t * old.cycles
            } else if src.frame.is_empty() { 0. } else { sample(&src.frame, t)[0] };
            let slot = (phase * total as f32) as u32 % total;
            let a = Vec2::new((slot % grid.x) as f32, (grid.y - 1 - slot / grid.x) as f32) / grid.as_vec2();
            let b = a + Vec2::ONE / grid.as_vec2();
            uv.extend([[a.x, a.y], [b.x, a.y], [b.x, b.y], [a.x, b.y]]);
            colors.extend([color.to_array(); 4]);
            indices.extend([idx, idx + 1, idx + 2, idx, idx + 2, idx + 3]);
        }
        let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
            .with_inserted_indices(Indices::U32(indices));
        if let Some(mut prev) = meshes.get_mut(&handle.0) {
            *prev = mesh
        } else {
            handle.0 = meshes.add(mesh)
        }
        visibility.set_if_neq(Visibility::Inherited);
    }
}
