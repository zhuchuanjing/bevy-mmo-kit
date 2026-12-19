//! 带透明度裁切的半透明粒子。裁切后仍使用标准材质的透明混合和距离雾。
use bevy::{
    asset::io::embedded::EmbeddedAssetRegistry,
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::AsBindGroup,
    shader::ShaderRef,
};
use std::path::Path;

const SHADER_PATH: &str = "bevy_mmo_fx/shaders/particle_alpha.wesl";

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct ParticleAlphaCutoff {}

impl MaterialExtension for ParticleAlphaCutoff {
    fn fragment_shader() -> ShaderRef {
        "embedded://bevy_mmo_fx/shaders/particle_alpha.wesl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

pub type AlphaTestedParticle = ExtendedMaterial<StandardMaterial, ParticleAlphaCutoff>;

/// 保留纹理和顶点相乘后透明度大于 0.01 的粒子像素。
pub fn alpha_tested_particle(texture: Handle<Image>) -> AlphaTestedParticle {
    ExtendedMaterial {
        base: StandardMaterial { base_color_texture: Some(texture), unlit: true, alpha_mode: AlphaMode::Blend, cull_mode: None, ..default() },
        extension: ParticleAlphaCutoff {},
    }
}

pub struct ParticleAlphaPlugin;

impl Plugin for ParticleAlphaPlugin {
    fn build(&self, app: &mut App) {
        let registry = app.world().resource::<EmbeddedAssetRegistry>();
        let path = Path::new(SHADER_PATH);
        registry.insert_asset(path.to_path_buf(), path, include_bytes!("../shaders/particle_alpha.wesl").as_slice());
        app.add_plugins(MaterialPlugin::<AlphaTestedParticle>::default());
    }
}
