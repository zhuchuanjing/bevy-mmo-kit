//! 单粒子循环公告板。粒子在局部竖轴运动，显示方向由场景相机决定。
use bevy::{
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError},
    shader::ShaderRef,
};
use serde::Deserialize;

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct Particle {
    #[texture(0)]
    #[sampler(1)]
    pub color: Handle<Image>,
    #[texture(2)]
    pub coverage: Handle<Image>,
    #[uniform(3)]
    pub params: Vec4,
}

impl Material for Particle {
    fn fragment_shader() -> ShaderRef {
        crate::shaders::paths().particle.into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }
    fn enable_shadows() -> bool {
        false
    }
    fn enable_prepass() -> bool {
        false
    }
    fn enable_oit() -> bool {
        false
    }
    fn specialize(
        _: &MaterialPipeline,
        desc: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        desc.primitive.cull_mode = None;
        Ok(())
    }
}

#[derive(Deserialize)]
pub struct Effect {
    duration: f32,
    pub size: f32,
    pub add: f32,
    pub filter: f32,
    // 归一化寿命、速度、入切线、出切线。
    velocity: Vec<[f32; 4]>,
}

impl Effect {
    pub fn validate(&self) -> Result<(), String> {
        if ![self.duration, self.size, self.add, self.filter].into_iter().all(f32::is_finite)
            || self.duration <= 0.
            || self.size <= 0.
            || self.velocity.len() < 2
            || self.velocity[0][0] != 0.
            || self.velocity.last().unwrap()[0] != 1.
            || self.velocity.iter().flatten().any(|n| !n.is_finite())
            || self.velocity.windows(2).any(|p| p[0][0] >= p[1][0])
        {
            return Err("粒子寿命、大小或速度曲线无效".into());
        }
        Ok(())
    }

    /// 分段积分 Unity 的三次 Hermite 速度曲线，不随渲染帧率累计误差。
    pub fn displacement(&self, elapsed: f32) -> f32 {
        let t = elapsed.rem_euclid(self.duration) / self.duration;
        let mut sum = 0.;
        for pair in self.velocity.windows(2) {
            let ([a, va, _, out_a], [b, vb, in_b, _]) = (pair[0], pair[1]);
            if t <= a {
                break;
            }
            let h = b - a;
            let u = ((t - a) / h).min(1.);
            let (u2, u3, u4) = (u * u, u * u * u, u * u * u * u);
            let blend = u3 - 0.5 * u4;
            sum += h * (va * (u - blend) + vb * blend + h * (out_a * (0.5 * u2 - 2. * u3 / 3. + 0.25 * u4) + in_b * (0.25 * u4 - u3 / 3.)));
        }
        sum * self.duration
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn velocity_integrates_over_each_lifetime() {
        let mut e = Effect { duration: 1., size: 0.64, add: 1., filter: 1., velocity: vec![[0., 0.2, 0., 0.], [0.5, -0.2, 0., 0.], [1., 0.2, 0., 0.]] };
        assert!(e.validate().is_ok());
        for (t, expected) in [(0., 0.), (0.25, 0.03125), (0.5, 0.), (0.75, -0.03125), (1., 0.), (83.25, 0.03125)] {
            assert!((e.displacement(t) - expected).abs() < 1e-6);
        }
        e.duration = 2.;
        e.velocity = vec![[0., 0., 1., 1.], [1., 1., 1., 1.]];
        assert!((e.displacement(1.) - 0.25).abs() < 1e-6);
        e.velocity.insert(0, [0.; 4]);
        assert!(e.validate().is_err());
    }
}
