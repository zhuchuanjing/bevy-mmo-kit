//! 随骨骼移动的网格发射器。一个发射器共用一组粒子，不同材质分遍绘制。
//!
//! 粒子在发射器网格的三角面上按面积均匀出生，随骨骼速度继承、湍流和自转积分，
//! 每帧按离相机远近排序后写进各绘制遍共用的动态网格。贴图与材质由游戏侧给出。
use crate::sprite_emitter::{Seed, Sprite, write_sprites};
use bevy::{
    camera::visibility::NoFrustumCulling,
    light::NotShadowCaster,
    math::Affine3A,
    prelude::*,
};
use serde::Deserialize;

/// 一个绘制遍：同一组粒子换一套贴图与混合方式。
#[derive(Deserialize, Clone)]
pub struct Layer {
    pub texture: String,
    pub tint: Vec4,
    pub gain: f32,
    pub contrast: f32,
    pub additive: bool,
}

#[derive(Deserialize, Clone)]
pub struct Source {
    bone: usize,
    offset: Vec3,
    rotation: Vec3,
    scale: Vec3,
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    triangles: Vec<[usize; 3]>,
    cdf: Vec<f32>,
    rate: [f32; 2],
    size: [f32; 2],
    life: [f32; 2],
    normal_speed: [f32; 2],
    velocity: Vec3,
    inherit: f32,
    turbulence: Vec3,
    spin: f32,
    world: bool,
    curve: [Vec4; 5],
    layers: Vec<Layer>,
}

struct Particle {
    position: Vec3,
    velocity: Vec3,
    angle: f32,
    spin: f32,
    size: f32,
    age: f32,
    life: f32,
}

#[derive(Component)]
pub struct Fountain {
    source: Source,
    seed: Seed,
    particles: Vec<Particle>,
    remainder: f32,
    previous: Option<Vec3>,
    passes: Vec<Entity>,
}

impl Source {
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    pub fn bone(&self) -> usize {
        self.bone
    }

    pub fn triangles(&self) -> usize {
        self.triangles.len()
    }

    /// 三角形面积累计分布，末项为 1。
    pub fn cdf(&self) -> &[f32] {
        &self.cdf
    }

    /// 粒子是否留在世界坐标。
    pub fn world(&self) -> bool {
        self.world
    }

    /// 粒子寿命范围。
    pub fn life(&self) -> [f32; 2] {
        self.life
    }

    /// 采样一个粒子。`frame` 是发射器根节点的世界变换，`parent_velocity` 是骨骼的移动速度。
    pub fn sample(&self, seed: &mut Seed, frame: Affine3A, parent_velocity: Vec3) -> (Vec3, Vec3, f32, f32, f32) {
        let particle = self.sample_particle(seed, frame, parent_velocity);
        (particle.position, particle.velocity, particle.angle, particle.life, particle.size)
    }

    fn sample_particle(&self, seed: &mut Seed, frame: Affine3A, parent_velocity: Vec3) -> Particle {
        let fraction = seed.unit();
        let [a, b, c] = self.triangles[self.cdf.partition_point(|&limit| limit < fraction)];
        // 根号采样使三角形内的落点按面积均匀分布。
        let u = seed.unit().sqrt();
        let v = seed.unit();
        let interpolate = |values: &[Vec3]| values[a] * (1. - u) + values[b] * (u * (1. - v)) + values[c] * (u * v);
        let local = interpolate(&self.positions);
        let normal = interpolate(&self.normals).normalize_or_zero() * seed.range(self.normal_speed);
        let velocity = self.velocity + parent_velocity * self.inherit;
        let (position, velocity) =
            if self.world { (frame.transform_point3(local), frame.transform_vector3(normal) + velocity) } else { (local, normal + frame.inverse().transform_vector3(velocity)) };
        Particle {
            position,
            velocity,
            age: 0.,
            life: seed.range(self.life),
            size: seed.range(self.size),
            angle: seed.unit() * std::f32::consts::TAU,
            spin: ((seed.unit() * 2. - 1.) * self.spin).to_radians(),
        }
    }
}

impl Fountain {
    /// 在骨骼下挂载发射器根节点，并按各层创建绘制遍。材质由游戏侧按层给出。
    pub fn attach<M: Material>(
        cmd: &mut Commands,
        source: &Source,
        bones: &[Entity],
        mut material: impl FnMut(&Layer) -> Handle<M>,
    ) -> Entity {
        let angles = source.rotation * std::f32::consts::PI / 180.;
        let pose = Transform { translation: source.offset, rotation: Quat::from_euler(EulerRot::YXZ, angles.y, angles.x, angles.z), scale: source.scale };
        let root = cmd.spawn((ChildOf(bones[source.bone]), pose, Visibility::Inherited)).id();
        let passes = source
            .layers
            .iter()
            .map(|layer| {
                cmd.spawn((ChildOf(root), Mesh3d::default(), MeshMaterial3d(material(layer)), NoFrustumCulling, NotShadowCaster, Visibility::Hidden)).id()
            })
            .collect();
        cmd.entity(root).insert(Fountain { source: source.clone(), seed: Seed(root.to_bits() as u32), particles: Vec::new(), previous: None, remainder: 0., passes });
        root
    }

    /// 积分一帧粒子并写进各绘制遍。帧间隔为零时不动。
    pub fn animate<M: Material>(
        &mut self,
        transform: &GlobalTransform,
        camera: &Transform,
        dt: f32,
        sprites: &mut Vec<Sprite>,
        meshes: &mut Assets<Mesh>,
        passes: &mut Query<(&mut Mesh3d, &mut Visibility), With<MeshMaterial3d<M>>>,
    ) {
        if dt <= 0. {
            return;
        }
        let frame = transform.affine();
        let inverse = frame.inverse();
        let Fountain { source, seed, particles, remainder, previous, passes: layers } = self;
        let origin = transform.translation();
        let velocity = previous.replace(origin).map_or(Vec3::ZERO, |last| (origin - last) / dt);
        particles.retain_mut(|p| {
            p.age += dt;
            if p.age >= p.life {
                return false;
            }
            p.velocity += source.turbulence * seed.xyz() * dt;
            p.position += p.velocity * dt;
            p.angle += p.spin * dt;
            true
        });
        *remainder += dt * seed.range(source.rate);
        while *remainder >= 1. {
            *remainder -= 1.;
            particles.push(source.sample_particle(seed, frame, velocity));
        }
        let distance = |p: &Particle| {
            let position = if source.world { p.position } else { frame.transform_point3(p.position) };
            position.distance_squared(camera.translation)
        };
        particles.sort_unstable_by(|a, b| distance(b).total_cmp(&distance(a)));
        sprites.clear();
        let right = inverse.transform_vector3(*camera.right());
        let up = inverse.transform_vector3(*camera.up());
        for p in particles.iter() {
            let t = p.age / p.life * 4.;
            let index = (t as usize).min(3);
            let color = source.curve[index].lerp(source.curve[index + 1], t - index as f32);
            let (s, c) = p.angle.sin_cos();
            let center = if source.world { inverse.transform_point3(p.position) } else { p.position };
            sprites.push(Sprite { center, color, right: (right * c + up * s) * (p.size * 0.5), up: (up * c - right * s) * (p.size * 0.5), uv_min: Vec2::ZERO, uv_max: Vec2::ONE });
        }
        let mut shared = None;
        for &entity in layers.iter() {
            let Ok((mut mesh, mut visibility)) = passes.get_mut(entity) else { continue };
            if sprites.is_empty() {
                visibility.set_if_neq(Visibility::Hidden);
                continue;
            }
            visibility.set_if_neq(Visibility::Inherited);
            if let Some(handle) = &shared {
                mesh.set_if_neq(Mesh3d(Handle::clone(handle)));
            } else {
                write_sprites(sprites, camera, meshes, &mut mesh);
                shared = Some(mesh.0.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(world: bool) -> Source {
        serde_json::from_str(&format!(
            r#"{{"bone":0,"offset":[0.0,0.0,0.0],"rotation":[0.0,0.0,0.0],"scale":[1.0,1.0,1.0],
                "positions":[[0.0,0.0,0.0],[1.0,0.0,0.0],[0.0,1.0,0.0]],
                "normals":[[0.0,0.0,1.0],[0.0,0.0,1.0],[0.0,0.0,1.0]],
                "triangles":[[0,1,2]],"cdf":[1.0],
                "rate":[4.0,4.0],"size":[0.2,0.3],"life":[0.4,0.9],"normal_speed":[0.0,0.0],
                "velocity":[0.0,1.0,0.0],"inherit":0.5,"turbulence":[0.0,0.0,0.0],"spin":90.0,"world":{world},
                "curve":[[1.0,1.0,1.0,1.0],[1.0,1.0,1.0,1.0],[1.0,1.0,1.0,1.0],[1.0,1.0,1.0,1.0],[1.0,1.0,1.0,0.0]],
                "layers":[{{"texture":"a.png","tint":[1.0,1.0,1.0,1.0],"gain":1.0,"contrast":1.0,"additive":true}}]}}"#
        ))
        .unwrap()
    }

    #[test]
    fn samples_stay_inside_the_emitter_triangle() {
        let source = source(false);
        assert_eq!(source.bone(), 0);
        assert_eq!(source.triangles(), 1);
        assert_eq!(source.layers().len(), 1);
        let mut seed = Seed(1);
        let frame = Affine3A::IDENTITY;
        for _ in 0..256 {
            let (position, velocity, angle, life, size) = source.sample(&mut seed, frame, Vec3::ZERO);
            assert!(position.x >= 0. && position.y >= 0. && position.x + position.y <= 1.0001);
            assert!(velocity.is_finite() && angle.is_finite());
            assert!((0.4..=0.9).contains(&life) && (0.2..=0.3).contains(&size));
        }
    }

    #[test]
    fn world_space_samples_follow_the_bone_frame() {
        let mut seed = Seed(7);
        let frame = Affine3A::from_translation(Vec3::new(500., 0., 0.));
        let (world, _, _, _, _) = source(true).sample(&mut seed, frame, Vec3::ZERO);
        assert!(world.x >= 500.);
        let mut seed = Seed(7);
        let (local, _, _, _, _) = source(false).sample(&mut seed, frame, Vec3::ZERO);
        assert!(local.x < 2.);
    }
}
