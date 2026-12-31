//! 预制体节点的网格发射、形状发射与生命周期曲线。每个实例独立计时，绘制共享贴图。
use bevy_mmo_core::curve::{enabled, phase, Key, PropertyKey, property, sample, validate_property};
use crate::prefab::{PlaybackTime, Surface};
use crate::prefab_glass::Glass;
use crate::prefab_glow::Glow;
use crate::sprite_emitter::write_quads;
use bevy::{
    camera::visibility::NoFrustumCulling,
    light::NotShadowCaster,
    math::Affine3A,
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
    #[serde(default)]
    cone_angle: f32,
    #[serde(default)]
    speed_limit: Option<[f32;2]>,
    #[serde(default)]
    random_direction: bool,
    #[serde(rename = "box", default)]
    extent: Vec3,
    #[serde(default)]
    limit: usize,
    #[serde(default)]
    prewarm: f32,
    #[serde(default)]
    alpha: Vec<(f32, f32)>,
    #[serde(default)]
    scale: Vec<Key<1>>,
    #[serde(default)]
    scale_min: Vec<Key<1>>,
    #[serde(default)]
    frame: Vec<Key<1>>,
    tiles: Option<UVec2>,
    legacy: Option<LegacyEmitter>,
}

#[derive(Deserialize)]
struct Burst {
    at: f32,
    count: u16,
}

#[derive(Deserialize)]
struct LegacyEmitter {
    #[serde(default)]
    burst: Option<Burst>,
    #[serde(default, rename = "sizeGrow")]
    growth: Vec<PropertyKey>,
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
    world_orbit: Vec3,
    #[serde(default)]
    integrate_rate: bool,
    #[serde(default, rename = "minSize")]
    min_size: Vec<PropertyKey>,
    #[serde(default, rename = "maxSize")]
    max_size: Vec<PropertyKey>,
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
                || !src.prewarm.is_finite() || src.prewarm < 0.
                || src.prewarm > 0. && (src.legacy.is_some()
                    || src.rate.iter().any(|rate| !rate.is_finite() || *rate <= 0. || f64::from(*rate) * f64::from(src.prewarm) > 65_536.))
                || !src.life.iter().all(|n| n.is_finite()) || src.life[0] < 0.
                || src.life[0] == 0. && (src.legacy.is_none() || src.life[1] <= 0.)
                || !src.damping.is_finite() || src.damping <= 0.
                || src.mode > 4
                || src
                    .mesh
                    .as_ref()
                    .is_some_and(|mesh| !mesh.valid())
                || src.mesh.is_none() && !matches!(src.shape, -1 | 0 | 2 | 4 | 5)
                || matches!(src.shape,0|4) && (!src.radius.is_finite() || src.radius < 0.)
                || src.shape==4 && !(0. ..=90.).contains(&src.cone_angle)
                || src.speed_limit.is_some_and(|[speed,damp]| !speed.is_finite() || speed<0. || !(0. ..=1.).contains(&damp))
                || src.random_direction && (!matches!(src.shape, 0 | 4) || src.mesh.is_some() || src.legacy.is_some())
            {
                return Err(format!("粒子节点 {} 形状、网格或发射参数错误", src.node));
            }
            if let Some(old) = &src.legacy {
                validate_property(&old.growth)?;
                validate_property(&old.min_size)?;
                validate_property(&old.max_size)?;
                if !old.world_orbit.is_finite() {
                    return Err(format!("粒子节点 {} 世界旋转轴无效", src.node));
                }
                if old.burst.as_ref().is_some_and(|b| {
                    !b.at.is_finite() || b.at < 0. || b.count == 0 || old.period.is_some()
                        || src.limit != 0 && usize::from(b.count) > src.limit
                }) || src.mesh.is_some() && old.tangent != Vec3::ZERO {
                    return Err(format!("粒子节点 {} 单次发射或网格切向速度错误", src.node));
                }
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
                "Particle Add" => 0.,
                "Particle AddSmooth" | "ParticleAddSoftMulColor" => -1.,
                "GlowEffectA_SrcColor" => -2.,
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
                Cloud { source: src.clone(), seed, particles: Vec::new(), delay: 0., fired: false, last: None, time: PlaybackTime::new(started) },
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
    fired: bool,
    last: Option<Vec3>,
    time: PlaybackTime,
}

struct Particle {
    origin: Vec3,
    velocity: Vec3,
    force: Vec3,
    size: f32,
    scale_mix: f32,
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
    fn direction(&mut self) -> Vec3 {
        let z = self.next() * 2. - 1.;
        let xy = Vec2::from_angle(self.next() * std::f32::consts::TAU) * (1. - z * z).sqrt();
        xy.extend(z)
    }
    fn xyz(&mut self) -> Vec3 {
        Vec3::new(self.next(), self.next(), self.next()) * 2. - Vec3::ONE
    }
}

fn multiplier(growth: f32) -> f32 {
    if growth >= 0. { 1. + growth } else { -growth }
}

impl LegacyEmitter {
    // 在本次存活区间累积相对增长。曲线回到零后保留已长出的尺寸。
    fn grow(&self, elapsed: f32, duration: f32) -> f32 {
        let steps = (duration * 120.).ceil().clamp(1., 256.) as usize;
        let dt = duration / steps as f32;
        let mut log_scale = 0.;
        for i in 0..steps {
            let t = elapsed - (i as f32 + 0.5) * dt;
            let t = phase(t, self.period);
            log_scale += multiplier(property(&self.growth, t, 0.)).ln();
        }
        (log_scale * dt).exp()
    }
}

/// 同时采样发射开关和速率上下界。关闭发射时保留调用方原有的随机数消费顺序。
pub fn emission_range(
    t: f32,
    emitting: bool,
    switch: &[PropertyKey],
    low: &[PropertyKey],
    high: &[PropertyKey],
    initial: [f32; 2],
) -> Option<[f32; 2]> {
    if !enabled(switch, t, emitting) {
        return None;
    }
    let lo = property(low, t, initial[0]).max(0.);
    Some([lo, property(high, t, initial[1]).max(lo)])
}

#[test]
fn emission_bounds_follow_the_switch_and_never_invert() {
    assert_eq!(emission_range(0., false, &[], &[], &[], [1., 2.]), None);
    assert_eq!(emission_range(0., true, &[], &[], &[], [3., 2.]), Some([3., 3.]));
    assert_eq!(emission_range(0., true, &[], &[], &[], [-3., 2.]), Some([0., 2.]));
}

impl Emitter {
    fn rate_at(&self, elapsed: f32) -> [f32; 2] {
        self.legacy.as_ref().map_or(self.rate, |old| {
            emission_range(phase(elapsed, old.period), old.emitting.unwrap_or(true),
                           &old.emission, &old.min_rate, &old.max_rate, self.rate).unwrap_or([0.; 2])
        })
    }

    fn birth(&self, rng: &mut Seed, frame: Affine3A, motion: Vec3, elapsed: f32, age: f32) -> Particle {
        // 只在出生时取初始粒径，避免旧粒子随发射器一起缩放。
        let size = self.legacy.as_ref().map_or(self.size, |old| {
            let t = (elapsed - age).max(0.);
            let t = phase(t, old.period);
            let lo = property(&old.min_size, t, self.size[0]).max(0.);
            [lo, property(&old.max_size, t, self.size[1]).max(lo)]
        });
        let (mut p, dir) = if let Some(mesh) = &self.mesh {
            mesh.sample(rng)
        } else if let Some(old) = &self.legacy {
            let mut q = rng.xyz();
            while q.length_squared() > 1. || q.length_squared() < old.min_range.powi(2) {
                q = rng.xyz();
            }
            (q * old.radius, Vec3::ZERO)
        } else {
            match self.shape {
                0 => {
                    let radial = rng.direction();
                    let initial = if self.random_direction { rng.direction() } else { radial };
                    (radial * self.radius * rng.next().cbrt(), initial)
                }
                4 => {
                    // 圆锥底面均匀发射，离中心越远，速度越接近发射锥的外侧。
                    let radial=Vec2::from_angle(rng.next()*std::f32::consts::TAU);
                    let fraction=rng.next().sqrt();
                    // 随机方向独立于圆锥底面上的出生点。未启用时保留原角度与抽样次序。
                    let initial = if self.random_direction {
                        rng.direction()
                    } else {
                        let (sin, cos) = (self.cone_angle.to_radians() * fraction).sin_cos();
                        (radial * sin).extend(cos)
                    };
                    ((radial * self.radius * fraction).extend(0.), initial)
                }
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
            size: rng.range(size),
            scale_mix: if self.scale_min.is_empty() { 1. } else { rng.next() },
            angle: rng.range(self.rotation),
            spin: rng.range(self.spin),
            life: rng.range(self.life),
            age,
        }
    }
}

// 速度限制跟随模拟时间积分，暂停或渲染掉帧时不会跳过发射器的阻尼。
fn limited_travel(p:&Particle,limit:f32,damp:f32)->(Vec3,Vec3) {
    const STEP:f32=1./60.;
    let mut remaining=p.age;
    let mut position=p.origin;
    let mut velocity=p.velocity;
    while remaining>0. {
        let dt=remaining.min(STEP);
        velocity+=p.force*dt;
        let speed=velocity.length();
        if speed>limit {
            let factor=1.-(1.-damp).powf(dt/STEP);
            velocity*=1.-factor*(1.-limit/speed);
        }
        position+=velocity*dt;
        remaining-=dt;
    }
    (position,velocity)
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

impl Cloud {
    fn warm(&mut self, frame: Affine3A) {
        let src = &self.source;
        let duration = f64::from(src.prewarm);
        let mut birth = 0.;
        // 按发射顺序清理到期粒子，使预热期间也遵守发射器容量。
        while birth < duration {
            self.particles.retain(|p| f64::from(p.age) + birth < f64::from(p.life));
            if src.limit == 0 || self.particles.len() < src.limit {
                self.particles.push(src.birth(&mut self.seed, frame, Vec3::ZERO, 0., -(birth as f32)));
            }
            birth += f64::from(self.seed.range(src.rate)).recip();
        }
        self.particles.retain_mut(|p| {
            p.age += src.prewarm;
            p.age < p.life
        });
        self.delay = (birth - duration) as f32;
    }

    fn advance(&mut self, global: &GlobalTransform, delta: f64) {
        if self.last.is_none() && self.source.prewarm > 0. {
            self.warm(global.affine());
        }
        let Cloud { source: src, particles, seed, delay, fired, last, time: playback } = self;
        let first = last.is_none();
        let step = playback.advance(delta);
        let dt = if first && src.legacy.as_ref().is_some_and(|old| src.mesh.is_some() || old.integrate_rate) { playback.elapsed } else { step } as f32;
        let elapsed = playback.elapsed as f32;
        let frame = global.affine();
        let now = global.translation();
        let motion = (now - last.replace(now).unwrap_or(now)) / dt.max(1e-6);
        particles.retain_mut(|p| {
            p.age += dt;
            p.age < p.life
        });
        if let Some(burst) = src.legacy.as_ref().and_then(|old| old.burst.as_ref()) {
            if !*fired && elapsed >= burst.at {
                *fired = true;
                let age = elapsed - burst.at;
                for _ in 0..burst.count {
                    let p = src.birth(seed, frame, motion, elapsed, age);
                    if p.age < p.life {
                        particles.push(p);
                    }
                }
            }
        } else if src.legacy.as_ref().is_some_and(|old| (src.mesh.is_some() || old.integrate_rate) && !old.min_rate.is_empty()) {
            // 动态发射率可能从零起步，不能按第一帧的微小速率预约下一颗。
            let rate = seed.range(src.rate_at(elapsed - dt * 0.5));
            if rate > 0. {
                *delay -= rate * dt;
                while *delay < 0. {
                    if src.limit == 0 || particles.len() < src.limit {
                        let p = src.birth(seed, frame, motion, elapsed, -*delay / rate);
                        if p.age < p.life {
                            particles.push(p);
                        }
                    }
                    *delay += 1.;
                }
            }
        } else {
            *delay -= dt;
            while *delay < 0. {
                let age = -*delay;
                let rate = src.rate_at((elapsed - age).max(0.));
                if rate[1] == 0. {
                    *delay = 0.;
                    break;
                }
                if src.limit == 0 || particles.len() < src.limit {
                    let p = src.birth(seed, frame, motion, elapsed, age);
                    if p.age < p.life {
                        particles.push(p)
                    }
                }
                let rate = seed.range(rate);
                *delay = if rate > 0. { *delay + rate.recip() } else { 0. };
            }
        }
        if let Some(old) = &src.legacy && !old.growth.is_empty() {
            for p in particles.iter_mut() {
                p.size *= old.grow(elapsed, p.age.min(dt));
            }
        }
    }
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
        let cloud = cloud.into_inner();
        cloud.advance(global, time.delta_secs_f64());
        let Cloud { source: src, particles, time: playback, .. } = cloud;
        let elapsed = playback.elapsed as f32;
        let frame = global.affine();
        let inv = frame.inverse();
        let now = global.translation();
        if particles.is_empty() || src.legacy.as_ref().is_some_and(|old| {
            let time = phase(elapsed, old.period);
            !enabled(&old.visibility, time, old.enabled)
        }) {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        }
        let mut positions = Vec::with_capacity(4 * particles.len());
        let mut colors = Vec::with_capacity(4 * particles.len());
        let mut uv = Vec::with_capacity(4 * particles.len());
        for p in particles.iter() {
            let t = p.age / p.life;
            let (travel, acceleration) = if src.damping == 1. {
                (p.age, 0.5 * p.age * p.age)
            } else {
                let decay = src.damping.ln();
                let travel = (decay * p.age).exp_m1() / decay;
                (travel, (travel - p.age) / decay)
            };
            let (local,particle_velocity)=if let Some([limit,damp])=src.speed_limit {
                limited_travel(p,limit,damp)
            } else { (p.origin+p.velocity*travel+p.force*acceleration,p.velocity) };
            let center = if let Some(legacy) = &src.legacy && legacy.local_orbit != Vec3::ZERO {
                if src.world {
                    now + Quat::from_scaled_axis(global.rotation() * legacy.local_orbit * p.age) * (local - now)
                } else {
                    frame.transform_point3(Quat::from_scaled_axis(legacy.local_orbit * p.age) * local)
                }
            } else if src.world { local } else { frame.transform_point3(local) };
            let center = if let Some(old) = &src.legacy && old.world_orbit != Vec3::ZERO {
                now + Quat::from_scaled_axis(old.world_orbit * p.age) * (center - now)
            } else { center };
            let size = if let Some(old) = &src.legacy {
                if old.growth.is_empty() { p.size * multiplier(src.growth).powf(p.age) } else { p.size }
            } else if src.scale.is_empty() { (p.size + src.growth * p.age).max(0.) } else {
                let hi=sample(&src.scale,t)[0];
                let lo=if src.scale_min.is_empty() { hi } else { sample(&src.scale_min,t)[0] };
                p.size*(lo+(hi-lo)*p.scale_mix)
            };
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
                let vel = frame.transform_vector3(particle_velocity);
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
        }
        write_quads(positions, uv, colors, None, bevy::asset::RenderAssetUsages::RENDER_WORLD, &mut meshes, &mut handle);
        visibility.set_if_neq(Visibility::Inherited);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn emitter() -> Emitter {
        serde_json::from_value(json!({
            "node": 0, "mode": 0, "rate": [0,0], "life": [1,1], "size": [1,1],
            "rotation": [0,0], "spin": [0,0], "speed": [2,2], "length": 1, "stretch": 0,
            "colors": [[0,[1,1,1,1]]],
            "material": {"texture": 1, "shader": "GlowEffectA_Add", "tint": [1,1,1,1],
                         "gain": 1, "contrast": 1, "st": [1,1,0,0]},
            "tiles": [1,1], "mesh": {"vertices": [[0,3,0]], "vertex_normals": [[1,0,0]]},
            "legacy": {"enabled": true, "minEmission": [], "maxEmission": [], "radius": [0,0,0],
                       "min_range": 0, "jitter": [0,0,0], "cycles": 1, "burst": {"at": 0.25, "count": 7},
                       "sizeGrow": [[0,3,null,null],[0.75,0,null,null]]}
        })).unwrap()
    }

    fn cloud(source: Arc<Emitter>) -> Cloud {
        Cloud { source, particles: vec![], seed: Seed(1), delay: 0., fired: false, last: None, time: PlaybackTime::new(None) }
    }

    #[test]
    fn cloud_replaces_extracted_quads_without_adding_normals() {
        use bevy::{asset::RenderAssetUsages, mesh::{Indices, VertexAttributeValues}};

        #[derive(Component)]
        struct Eye;
        let mut app = App::new();
        let mut clock = Time::<()>::default();
        clock.advance_by(std::time::Duration::from_millis(250));
        app.insert_resource(clock).init_resource::<Assets<Mesh>>().add_systems(Update, animate::<Eye>);
        app.world_mut().spawn((Eye, GlobalTransform::IDENTITY));
        let id = app.world_mut().spawn((
            cloud(Arc::new(emitter())), GlobalTransform::IDENTITY, Mesh3d::default(), Visibility::Hidden,
        )).id();
        let mut previous = None;
        for _ in 0..2 {
            app.update();
            assert_eq!(*app.world().get::<Visibility>(id).unwrap(), Visibility::Inherited);
            let key = app.world().get::<Mesh3d>(id).unwrap().0.id();
            assert_eq!(*previous.get_or_insert(key), key);
            let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
            let mesh = meshes.get_mut_untracked(key).unwrap();
            assert_eq!(mesh.asset_usage, RenderAssetUsages::RENDER_WORLD);
            let gpu = mesh.take_gpu_data().unwrap();
            assert_eq!(gpu.count_vertices(), 28);
            assert!(!gpu.contains_attribute(Mesh::ATTRIBUTE_NORMAL));
            assert!(matches!(gpu.indices(), Some(Indices::U16(ix)) if ix.len() == 42));
            let Some(VertexAttributeValues::Float32x2(uv)) = gpu.attribute(Mesh::ATTRIBUTE_UV_0) else { panic!() };
            assert_eq!(uv[..4], [[0., 0.], [1., 0.], [1., 1.], [0., 1.]]);
        }
    }

    #[test]
    fn one_shot_per_instance_and_growth_only_while_alive() {
        let source = Arc::new(emitter());
        let mut c = cloud(source.clone());
        let frame = GlobalTransform::IDENTITY;
        c.advance(&frame, 0.125);
        assert!(c.particles.is_empty());
        c.advance(&frame, 0.125);
        assert_eq!(c.particles.len(), 7);
        assert_eq!(c.particles[0].origin, Vec3::Y * 3.);
        assert_eq!(c.particles[0].velocity, Vec3::X * 2.);
        c.advance(&frame, 0.5);
        c.advance(&frame, 0.125);
        assert_eq!(c.particles.len(), 7);
        assert!((c.particles[0].size - 2.).abs() < 1e-5);
        let mut late = cloud(source.clone());
        late.advance(&frame, 0.875);
        assert_eq!(late.particles.len(), 7);
        assert!((late.particles[0].size - c.particles[0].size).abs() < 1e-5);
        c.advance(&frame, 1.);
        assert!(c.particles.is_empty());
        let mut expired = cloud(source);
        expired.advance(&frame, 1.25);
        assert!(expired.particles.is_empty());
    }

    #[test]
    fn animated_rate_can_start_at_zero() {
        let mut src = emitter();
        src.life = [2., 2.];
        let old = src.legacy.as_mut().unwrap();
        old.burst = None;
        old.min_rate = serde_json::from_value(json!([[0,0,16,16],[1,16,16,16]])).unwrap();
        let mut c = cloud(Arc::new(src));
        for _ in 0..64 {
            c.advance(&GlobalTransform::IDENTITY, 1. / 64.);
        }
        assert_eq!(c.particles.len(), 8);
    }

    #[test]
    fn cone_particles_stay_in_the_disk_and_slow_with_elapsed_time() {
        let mut src = emitter();
        src.legacy = None;
        src.mesh = None;
        src.shape = 4;
        src.radius = 2.;
        src.cone_angle = 30.;
        let mut seed = Seed(8);
        for _ in 0..128 {
            let p = src.birth(&mut seed, Affine3A::IDENTITY, Vec3::ZERO, 0., 0.25);
            assert_eq!(p.origin.z, 0.);
            assert!(p.origin.length() <= 2.);
            let angle = p.origin.length() / 2. * 30_f32.to_radians();
            assert!((p.velocity.z - 2. * angle.cos()).abs() < 1e-5);
            let (pos, vel) = limited_travel(&p, 1., 1.);
            assert!((pos.distance(p.origin) - 0.25).abs() < 1e-5);
            assert!((vel.length() - 1.).abs() < 1e-5);
        }
    }

    #[test]
    fn cone_samples_disk_with_independent_random_direction() {
        let mut src = emitter();
        src.legacy = None;
        src.mesh = None;
        src.shape = 4;
        src.cone_angle = 30.;
        src.radius = 2.;
        src.rate = [10., 10.];
        src.random_direction = true;
        let mut seed = Seed(6);
        let mut radial_sum = 0.;
        let mut outward = 0;
        let mut below = 0;
        for _ in 0..4096 {
            let p = src.birth(&mut seed, Affine3A::IDENTITY, Vec3::ZERO, 0., 0.);
            assert_eq!(p.origin.z, 0.);
            assert!(p.origin.length() <= 2.000001 && (p.velocity.length() - 2.).abs() < 1e-5);
            radial_sum += p.origin.length_squared() / 4.;
            outward += u32::from(p.origin.dot(p.velocity) > 0.);
            below += u32::from(p.velocity.z < 0.);
        }
        assert!((0.47..0.53).contains(&(radial_sum / 4096.)));
        assert!((1800..2300).contains(&outward));
        assert!((1800..2300).contains(&below));
        let textures = HashMap::from([(1, (Handle::default(), Handle::default()))]);
        let sources = Sources { emitters: vec![src] };
        assert!(sources.prepare(1, &mut Assets::default(), &textures).is_ok());
    }

    #[test]
    fn sphere_samples_volume_with_optional_independent_direction() {
        let mut src = emitter();
        src.legacy = None;
        src.mesh = None;
        src.shape = 0;
        src.radius = 1.;
        let mut seed = Seed(6);
        for _ in 0..32 {
            let p = src.birth(&mut seed, Affine3A::IDENTITY, Vec3::ZERO, 0., 0.);
            assert!(p.origin.normalize().dot(p.velocity.normalize()) > 0.9999);
        }
        src.random_direction = true;
        let mut radial_sum = 0.;
        let mut outward = 0;
        let mut below = 0;
        for _ in 0..4096 {
            let p = src.birth(&mut seed, Affine3A::IDENTITY, Vec3::ZERO, 0., 0.);
            assert!(p.origin.length() <= 1.000001 && (p.velocity.length() - 2.).abs() < 1e-5);
            radial_sum += p.origin.length().powi(3);
            outward += u32::from(p.origin.dot(p.velocity) > 0.);
            below += u32::from(p.origin.z < 0.);
        }
        assert!((0.47..0.53).contains(&(radial_sum / 4096.)));
        assert!((1800..2300).contains(&outward) && (1800..2300).contains(&below));
    }

    #[test]
    fn continuous_prewarm_uses_the_same_emission_phase_and_capacity() {
        let mut warmed = emitter();
        warmed.legacy = None;
        warmed.rate = [8., 8.];
        warmed.life = [0.390625, 0.390625];
        warmed.limit = 2;
        warmed.prewarm = 1.;
        let source = Arc::new(warmed);
        let mut warm = cloud(source.clone());
        let frame = GlobalTransform::IDENTITY;
        let mut regular = emitter();
        regular.legacy = None;
        regular.rate = source.rate;
        regular.life = source.life;
        regular.limit = source.limit;
        let mut cold = cloud(Arc::new(regular));
        // 细分帧以免普通路径在一次更新内先清理、再发射时跨过粒子到期点。
        let step = 1. / 128.;
        for _ in 0..128 {
            cold.advance(&frame, step);
        }
        for _ in 0..128 {
            warm.advance(&frame, step);
            cold.advance(&frame, step);
            let ages = |cloud: &Cloud| cloud.particles.iter().map(|p| p.age).collect::<Vec<_>>();
            assert_eq!(ages(&warm), ages(&cold));
            assert_eq!(warm.seed.0, cold.seed.0);
        }
    }

    #[test]
    fn size_is_sampled_at_birth_even_on_a_late_frame() {
        let mut src = emitter();
        let old = src.legacy.as_mut().unwrap();
        old.growth.clear();
        old.min_size = serde_json::from_value(json!([[0,1,4,4],[1,5,4,4]])).unwrap();
        old.max_size = serde_json::from_value(json!([[0,1,4,4],[1,5,4,4]])).unwrap();
        let mut c = cloud(Arc::new(src));
        c.advance(&GlobalTransform::IDENTITY, 0.75);
        assert_eq!(c.particles.len(), 7);
        c.advance(&GlobalTransform::IDENTITY, 0.125);
        assert!(c.particles.iter().all(|p| p.size == 2.));
    }

    #[test]
    fn separate_glow_instance_clocks_and_blend_modes() {
        let graph: crate::prefab::Prefab = serde_json::from_value(json!({
            "nodes": [{"name":"r","position":[0,0,0],"rotation":[0,0,0,1],"scale":[1,1,1],"mesh":1,"material":1,
                "track":{"clip":0,"tint_axes":[[],[],[],[[0,0,1,1],[1,1,1,1]]],
                         "offset_axes":[[[0,0,2,2],[1,2,2,2]],[]]}}],
            "clips":[{"owner":0,"duration":1,"looping":false}],
            "materials":{"1":{"texture":1,"shader":"GlowEffectA_Add","gain":1,"contrast":0,"st":[1,1,0,1],"tint":[1,1,1,1]}},
            "meshes":{"1":{"positions":[[0,0,0]],"uv":[[0,0]],"colors":[[1,1,1,1]],"indices":[0,0,0]}}
        })).unwrap();
        graph.validate().unwrap();
        for t in [0.75, 0.25, 1.25] {
            let mut tint = Vec4::ONE;
            graph.apply_tint(0, t, &mut tint);
            assert_eq!(tint.w, (t as f32).min(1.));
            assert_eq!(graph.pose(0,t).1, Vec4::new(1.,1.,2.*tint.w,1.));
        }
        for (shader, screen) in [("Particle Add",false), ("Particle AddSmooth",true),
                                 ("ParticleAddSoftMulColor",true), ("GlowEffectA_SrcColor",true)] {
            let mut src = emitter();
            src.material.shader = shader.to_string();
            let mut assets = Assets::default();
            let images = HashMap::from([(1, (Handle::default(), Handle::default()))]);
            let sources = Sources { emitters: vec![src] };
            let clouds = sources.prepare(1, &mut assets, &images).unwrap();
            let Look::Glow(h) = &clouds.0[0].1 else { panic!() };
            assert_eq!(assets.get(h).unwrap().adjustment.z < 0., screen);
        }
    }

    #[test]
    fn rejects_invalid_burst_and_growth() {
        for i in 0..5 {
            let mut src = emitter();
            let old = src.legacy.as_mut().unwrap();
            match i {
                0 => old.burst.as_mut().unwrap().at = -1.,
                1 => old.burst.as_mut().unwrap().count = 0,
                2 => old.period = Some(1.),
                3 => src.limit = 6,
                _ => old.growth.reverse(),
            }
            let sources = Sources { emitters: vec![src] };
            let images = HashMap::from([(1, (Handle::default(), Handle::default()))]);
            assert!(sources.prepare(1, &mut Assets::default(), &images).is_err());
        }
    }

    #[test]
    fn separate_scale_axes_preserve_steps() {
        let graph: crate::prefab::Prefab = serde_json::from_value(json!({
            "nodes": [{"name":"root","position":[0,0,0],"rotation":[0,0,0,1],"scale":[1,1,1],
                       "track":{"clip":0,"scale_axes":[[[0,1,2,2],[1,3,2,2]],[],[[0,1,null,null],[1,4,null,null]]]}}],
            "clips": [{"owner":0,"duration":1,"looping":false}], "meshes": {}, "materials": {}
        })).unwrap();
        graph.validate().unwrap();
        assert_eq!(graph.pose(0, 0.5).0.scale, Vec3::new(2., 1., 1.));
        assert_eq!(graph.pose(0, 1.).0.scale.z, 4.);
    }
}
