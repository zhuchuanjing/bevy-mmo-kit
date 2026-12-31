//! 旧版场景的椭球/网格粒子发射器。每组材质共用一个动态网格，按出生时刻求位置。
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use serde::Deserialize;

mod emission;
pub use emission::{Damping, EmissionMesh, sample_ramp};

#[derive(Deserialize)]
pub struct Emitter {
    origin: [f32; 3],
    basis: [[f32; 3]; 3],
    mesh: Vec<[f32; 3]>,
    velocity: [f32; 3],
    jitter: [f32; 3],
    acceleration: [f32; 3],
    turbulence: [f32; 3],
    damping: f32,
    size: [f32; 2],
    life: [f32; 2],
    rate: f32,
    grow: f32,
    spin: [f32; 2],
    rotate: bool,
    curve: [[f32; 4]; 5],
    stretch: u8,
    frames: [u32; 2],
}

/// 一组发射器。`gate` 给出关联的机关序号，机关打开期间才发射。
#[derive(Component, Deserialize)]
pub struct EmitterGroup {
    texture: u32,
    additive: bool,
    emitters: Vec<Emitter>,
    #[serde(default)]
    gate: Option<usize>,
    #[serde(skip)]
    activated: Option<f32>,
    #[serde(skip)]
    petals: bool,
}

impl EmitterGroup {
    pub fn texture(&self) -> u32 {
        self.texture
    }

    pub fn additive(&self) -> bool {
        self.additive
    }

    /// 关联的机关序号，没有关联时为 `None`。
    pub fn gate(&self) -> Option<usize> {
        self.gate
    }

    /// 落花一类的横向风与翻转。
    pub fn set_petals(&mut self, petals: bool) {
        self.petals = petals;
    }

    /// 把原版每帧参数换成可积分的量：增长率取对数，转速取弧度。
    pub fn normalize(&mut self) {
        for e in &mut self.emitters {
            // ParticleAnimator.sizeGrow 是每秒的相对增长率，不能作为世界单位加到直径上。
            e.grow = if e.grow >= 0. { e.grow.ln_1p() } else { (-e.grow).ln() };
            e.spin = e.spin.map(f32::to_radians);
        }
    }

    /// 按机关状态发射一帧粒子，返回本组是否可见。`gate_open` 为 `None` 表示不关联机关。
    pub fn update(&mut self, now: f32, gate_open: Option<bool>, camera: &Transform, sprites: &mut Vec<Sprite>) -> bool {
        let max_age = if let Some(open) = gate_open {
            if !open {
                self.activated = None;
                return false;
            }
            now - *self.activated.get_or_insert(now)
        } else {
            f32::INFINITY
        };
        sprites.clear();
        for emitter in &self.emitters {
            emitter.emit(now, max_age, camera, self.petals, sprites);
        }
        if sprites.is_empty() {
            return false;
        }
        if !self.additive {
            sprites.sort_unstable_by(|a, b| b.center.distance_squared(camera.translation).total_cmp(&a.center.distance_squared(camera.translation)));
        }
        true
    }
}

/// 线性同余随机数。相位随出生种子固定，不卡在帧率上。
pub struct Seed(pub u32);

impl Seed {
    pub fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 8) as f32 / 16777216.
    }
    pub fn xyz(&mut self) -> Vec3 {
        Vec3::new(self.unit(), self.unit(), self.unit()) * 2. - Vec3::ONE
    }
    pub fn range(&mut self, [lo, hi]: [f32; 2]) -> f32 {
        lo + (hi - lo) * self.unit()
    }
}

/// 一个朝向相机的粒子面片。
pub struct Sprite {
    pub center: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub color: Vec4,
    pub uv_min: Vec2,
    pub uv_max: Vec2,
}

impl Emitter {
    fn emit(&self, time: f32, max_age: f32, camera: &Transform, petals: bool, batch: &mut Vec<Sprite>) {
        let origin = Vec3::from_array(self.origin);
        let fade = ((200. - origin.distance(camera.translation)) / 45.).clamp(0., 1.);
        if fade == 0. {
            return;
        }
        let base_seed = origin.x.to_bits().rotate_left(11) ^ origin.z.to_bits();
        let clock = time * self.rate + Seed(base_seed).unit();
        let count = (self.life[1] * self.rate).ceil() as i32;
        for n in 0..count {
            let age = (n as f32 + clock.fract()) / self.rate;
            if age > max_age { break; }
            let mut rng = Seed(base_seed ^ ((clock as i32 - n) as u32).wrapping_mul(0x9e3779b9));
            let t = age / rng.range(self.life);
            if t >= 1. {
                continue;
            }
            let offset = if self.mesh.is_empty() {
                let mut random = rng.xyz();
                while random.length_squared() > 1. {
                    random = rng.xyz()
                }
                Mat3::from_cols_array_2d(&self.basis) * random
            } else {
                Vec3::from_array(self.mesh[(rng.unit() * self.mesh.len() as f32) as usize])
            };
            let velocity = Vec3::from_array(self.velocity) + rng.xyz() * Vec3::from_array(self.jitter);
            let force = Vec3::from_array(self.acceleration) + rng.xyz() * Vec3::from_array(self.turbulence);
            let travel = if self.damping == 1. { age } else { (self.damping.powf(age) - 1.) / self.damping.ln() };
            let mut center = origin + offset + velocity * travel + force * age * age * 0.5;
            let size = rng.range(self.size) * (self.grow * age).exp() * 0.5;
            let mut angle = if self.rotate { std::f32::consts::TAU * rng.unit() } else { 0. } + age * (self.spin[0] + (rng.unit() * 2. - 1.) * self.spin[1]);
            // 落花施加横向风和翻转。
            let mut tilt = 1.;
            if petals {
                let phase = rng.unit() * std::f32::consts::TAU;
                let flutter = phase + age * rng.range([2.4, 4.1]);
                let (sway, roll) = flutter.sin_cos();
                let gust = (time * 1.2 - center.x * 0.36 - center.z * 0.27).sin();
                let drift = age * 0.12 + age.min(1.) * (0.32 * gust + 0.16 * sway);
                center += Vec3::new(drift, 0., drift * 0.56 + 0.12 * age.min(1.) * roll);
                angle += phase + age * rng.range([-1.4, 1.4]) + 0.55 * sway;
                tilt = 0.24 + 0.76 * roll.abs();
            }
            let (s, c) = angle.sin_cos();
            let (right, up) = match self.stretch {
                4 => (Vec3::X, Vec3::Z),
                5 => (Vec3::Y.cross(camera.translation - center).normalize_or_zero(), Vec3::Y),
                3 => {
                    let up = (velocity + force * age).normalize_or_zero();
                    (up.cross(*camera.forward()).normalize_or_zero(), up)
                }
                _ => (*camera.right(), *camera.up()),
            };
            let frame = (t * (self.frames[0] * self.frames[1]) as f32) as u32;
            let tile = UVec2::new(frame % self.frames[0], frame / self.frames[0]).as_vec2();
            let grid = UVec2::from_array(self.frames).as_vec2();
            let ix = ((t * 4.) as usize).min(3);
            let value = Vec4::from_array(self.curve[ix]).lerp(Vec4::from_array(self.curve[ix + 1]), (t * 4.).fract());
            let mut color = value.truncate().powf(2.2).extend((value.w * fade).min(1.));
            let axis_x = (right * c + up * s) * size;
            let axis_y = (up * c - right * s) * (size * tilt);
            if petals {
                color = (color.truncate() * (0.78 + 0.32 * tilt)).extend(color.w * (age * 4.).min(1.));
            }
            batch.push(Sprite { center, right: axis_x, up: axis_y, color, uv_min: tile / grid, uv_max: (tile + Vec2::ONE) / grid });
        }
    }
}

/// 把一组粒子面片写进动态网格。已有网格时原地替换，避免每帧换句柄。
pub fn write_sprites(sprites: &[Sprite], camera: &Transform, meshes: &mut Assets<Mesh>, handle: &mut Mesh3d) {
    write_sprites_with_usage(sprites, camera, RenderAssetUsages::default(), meshes, handle);
}

/// 对渲染后不再读取的动态顶点可指定仅保留渲染世界副本。
pub fn write_sprites_with_usage(sprites: &[Sprite], camera: &Transform, usage: RenderAssetUsages, meshes: &mut Assets<Mesh>, handle: &mut Mesh3d) {
    let mut batch = SpriteBatch::with_capacity(sprites.len());
    for sprite in sprites {
        batch.push(sprite);
    }
    batch.write(Some((-*camera.forward()).to_array()), usage, meshes, handle);
}

fn quad_indices(count: usize) -> Indices {
    // 65535 是图形后端的图元重启值。按整批顶点数直接分配，避免先生成一份宽索引。
    let mut indices = if count <= u16::MAX as usize / 4 {
        Indices::U16(Vec::with_capacity(count * 6))
    } else {
        Indices::U32(Vec::with_capacity(count * 6))
    };
    indices.extend((0..count as u32).flat_map(|quad| {
        let i = quad * 4;
        [i, i + 1, i + 2, i, i + 2, i + 3]
    }));
    indices
}

/// 直接展开粒子四角，不保留中间精灵列表。用于无光照面片和动态粒子网格。
#[derive(Default)]
pub struct SpriteBatch {
    positions: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
}

impl SpriteBatch {
    pub fn with_capacity(count: usize) -> Self {
        let n = count * 4;
        Self { positions: Vec::with_capacity(n), uv: Vec::with_capacity(n), colors: Vec::with_capacity(n) }
    }

    pub fn push(&mut self, sprite: &Sprite) {
        let Sprite { center: p, right: r, up: u, color, uv_min: a, uv_max: b } = *sprite;
        self.push_quad([p - r - u, p + r - u, p + r + u, p - r + u], Vec2::new(a.x, b.y), Vec2::new(b.x, a.y), color);
    }

    /// 从左下角起逆时针排列，a 与 b 分别对应第一个和第三个顶点的 UV。
    pub fn push_quad(&mut self, corners: [Vec3; 4], a: Vec2, b: Vec2, color: Vec4) {
        self.positions.extend(corners.map(|v| v.to_array()));
        self.uv.extend([[a.x, a.y], [b.x, a.y], [b.x, b.y], [a.x, b.y]]);
        self.colors.extend([color.to_array(); 4]);
    }

    pub fn into_mesh(self, usage: RenderAssetUsages) -> Mesh {
        let count = self.positions.len() / 4;
        Mesh::new(PrimitiveTopology::TriangleList, usage)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uv)
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors)
            .with_inserted_indices(quad_indices(count))
    }

    pub(crate) fn write(self, normal: Option<[f32; 3]>, usage: RenderAssetUsages, meshes: &mut Assets<Mesh>, handle: &mut Mesh3d) {
        let n = self.positions.len();
        let mut mesh = self.into_mesh(usage);
        if let Some(normal) = normal {
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![normal; n]);
        }
        if let Some(mut old) = meshes.get_mut(&handle.0) {
            *old = mesh;
        } else {
            handle.0 = meshes.add(mesh);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quad_indices_keep_triangle_order_and_skip_u16_restart() {
        for count in [0, 1, 16_383, 16_384, 16_385] {
            let indices = quad_indices(count);
            assert_eq!(matches!(&indices, Indices::U16(_)), count < 16_384);
            assert_eq!(indices.len(), count * 6);
            for (slot, index) in indices.iter().enumerate() {
                assert_eq!(index, slot / 6 * 4 + [0, 1, 2, 0, 2, 3][slot % 6]);
            }
        }
    }

    #[test]
    fn extracted_sprites_reuse_handle_and_refresh_bounds() {
        use bevy::{camera::primitives::{Aabb, MeshAabb}, mesh::VertexAttributeValues};

        let mut meshes = Assets::default();
        let mut handle = Mesh3d::default();
        let mut previous = None;
        for x in [0., 8.] {
            let sprite = Sprite {
                center: Vec3::X * x, right: Vec3::X, up: Vec3::Y, color: Vec4::ONE,
                uv_min: Vec2::ZERO, uv_max: Vec2::ONE,
            };
            write_sprites(&[sprite], &Transform::IDENTITY, &mut meshes, &mut handle);
            assert_eq!(*previous.get_or_insert(handle.0.id()), handle.0.id());
            let mesh = meshes.get_mut_untracked(&handle.0).unwrap();
            assert_eq!(mesh.asset_usage, RenderAssetUsages::default());
            mesh.asset_usage = RenderAssetUsages::RENDER_WORLD;
            let bounds = Aabb::from_min_max(Vec3::new(x - 1., -1., 0.), Vec3::new(x + 1., 1., 0.));
            assert_eq!(mesh.get_aabb(), Some(bounds));
            let gpu = mesh.take_gpu_data().unwrap();
            assert_eq!(mesh.get_aabb(), Some(bounds));
            assert!(mesh.try_attribute(Mesh::ATTRIBUTE_POSITION).is_err() && mesh.try_indices().is_err());
            assert_eq!(gpu.attribute(Mesh::ATTRIBUTE_NORMAL), Some(&VertexAttributeValues::Float32x3(vec![[0., 0., 1.]; 4])));
            assert_eq!(gpu.attribute(Mesh::ATTRIBUTE_UV_0), Some(&VertexAttributeValues::Float32x2(vec![
                [0., 1.], [1., 1.], [1., 0.], [0., 0.],
            ])));
            assert_eq!(gpu.attribute(Mesh::ATTRIBUTE_COLOR), Some(&VertexAttributeValues::Float32x4(vec![[1.; 4]; 4])));
        }
    }

    fn group() -> EmitterGroup {
        let mut group: EmitterGroup = serde_json::from_str(
            r#"{"texture":781,"additive":false,"gate":3,"emitters":[{"origin":[0.0,10.0,0.0],"basis":[[1.0,0.0,0.0],[0.0,1.0,0.0],[0.0,0.0,1.0]],"mesh":[],"velocity":[0.0,-1.0,0.0],"jitter":[0.1,0.1,0.1],"acceleration":[0.0,0.0,0.0],"turbulence":[0.0,0.0,0.0],"damping":1.0,"size":[0.2,0.4],"life":[1.0,2.0],"rate":8.0,"grow":0.5,"spin":[90.0,10.0],"rotate":true,"curve":[[1.0,1.0,1.0,1.0],[1.0,1.0,1.0,1.0],[1.0,1.0,1.0,1.0],[1.0,1.0,1.0,1.0],[1.0,1.0,1.0,0.0]],"stretch":0,"frames":[1,1]}]}"#,
        )
        .unwrap();
        group.normalize();
        group
    }

    #[test]
    fn normalize_turns_growth_and_spin_into_integrable_rates() {
        let group = group();
        assert!((group.emitters[0].grow - 0.5f32.ln_1p()).abs() < 1e-6);
        assert!((group.emitters[0].spin[0] - 90f32.to_radians()).abs() < 1e-6);
        // 负增长率按缩小处理。
        let mut negative = group;
        negative.emitters[0].grow = -0.5;
        negative.normalize();
        assert!(negative.emitters[0].grow < 0.);
    }

    #[test]
    fn gate_state_gates_emission_and_resets_the_clock() {
        let mut group = group();
        assert_eq!(group.texture(), 781);
        assert_eq!(group.gate, Some(3));
        let camera = Transform::from_xyz(0., 10., -5.);
        let mut sprites = Vec::new();
        // 机关关闭时不发射。
        assert!(!group.update(10., Some(false), &camera, &mut sprites));
        assert!(sprites.is_empty());
        assert_eq!(group.activated, None);
        // 打开后从开启时刻起算寿命，刚打开时粒子还没出生。
        assert!(!group.update(10., Some(true), &camera, &mut sprites));
        assert_eq!(group.activated, Some(10.));
        assert!(group.update(12., Some(true), &camera, &mut sprites));
        assert!(!sprites.is_empty());
        // 关闭后重新打开，寿命从新的开启时刻起算。
        assert!(!group.update(20., Some(false), &camera, &mut sprites));
        assert!(!group.update(20.5, Some(true), &camera, &mut sprites));
        assert_eq!(group.activated, Some(20.5));
        // 不关联机关时始终发射。
        let mut free = group;
        free.gate = None;
        assert!(free.update(0., None, &camera, &mut sprites));
    }

    #[test]
    fn sprites_fade_out_with_distance_and_respect_frame_tiles() {
        let mut group = group();
        group.gate = None;
        let mut sprites = Vec::new();
        // 相机在两百米外时整组淡出。
        assert!(!group.update(1., None, &Transform::from_xyz(0., 10., -300.), &mut sprites));
        assert!(group.update(1., None, &Transform::from_xyz(0., 10., -20.), &mut sprites));
        for sprite in &sprites {
            assert!(sprite.color.w > 0. && sprite.color.w <= 1.);
            assert!(sprite.right.length() > 0. && sprite.up.length() > 0.);
        }
    }
}
