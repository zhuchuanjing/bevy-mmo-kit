use bevy::{
    anti_alias::{
        contrast_adaptive_sharpening::ContrastAdaptiveSharpening, fxaa::fxaa, smaa::smaa,
    },
    asset::io::embedded::EmbeddedAssetRegistry,
    core_pipeline::{
        Core3dSystems,
        fullscreen_material::{FullscreenMaterial, FullscreenMaterialPlugin},
        tonemapping::tonemapping,
    },
    ecs::{schedule::ScheduleConfigs, system::BoxedSystem},
    prelude::*,
    render::{RenderApp, extract_component::ExtractComponent, render_resource::ShaderType},
    shader::ShaderRef,
};
use std::path::Path;

const SOURCE: &str =
    "bevy_anti_alias/contrast_adaptive_sharpening/robust_contrast_adaptive_sharpening.wesl";
const SHADER: &str = "embedded://bevy_mmo_render/shaders/webgl_cas.wesl";

#[derive(Component, ExtractComponent, ShaderType, Clone, Copy)]
#[extract_app(RenderApp)]
pub(super) struct WebGlCas {
    sharpness: f32,
    _padding_0: f32,
    _padding_1: f32,
    _padding_2: f32,
}

impl Default for WebGlCas {
    fn default() -> Self {
        Self {
            sharpness: ContrastAdaptiveSharpening::default().sharpening_strength,
            _padding_0: 0.0,
            _padding_1: 0.0,
            _padding_2: 0.0,
        }
    }
}

impl FullscreenMaterial for WebGlCas {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    fn schedule_configs(system: ScheduleConfigs<BoxedSystem>) -> ScheduleConfigs<BoxedSystem> {
        system
            .in_set(Core3dSystems::PostProcess)
            .after(tonemapping)
            .after(fxaa)
            .after(smaa)
    }
}

pub(super) fn install(app: &mut App) {
    let registry = app.world().resource::<EmbeddedAssetRegistry>();
    let path = Path::new(SOURCE);
    let source = registry
        .remove_asset(path)
        .expect("Bevy CAS 着色器路径已变化");
    let source = source.value().to_vec();
    let shader = std::str::from_utf8(&source).expect("Bevy CAS 着色器需要 UTF-8");
    let uniform = "    sharpness: f32,";
    assert_eq!(
        shader.matches(uniform).count(),
        1,
        "Bevy CAS 参数布局已变化"
    );
    // 沿用 Bevy 原锐化着色器，只将 Rust 与 WESL 的 uniform 一起补齐到 WebGL2 要求的 16 字节。
    let aligned = shader.replace(
        uniform,
        "    sharpness: f32,\n    padding_0: f32,\n    padding_1: f32,\n    padding_2: f32,",
    );
    registry.insert_asset(path.to_owned(), path, source);
    let path = Path::new(SHADER.strip_prefix("embedded://").unwrap());
    registry.insert_asset(path.to_owned(), path, aligned.into_bytes());
    app.add_plugins(FullscreenMaterialPlugin::<WebGlCas>::default());
}

#[test]
fn webgl_cas_uniform_is_sixteen_bytes() {
    assert_eq!(WebGlCas::min_size().get(), 16);
}
