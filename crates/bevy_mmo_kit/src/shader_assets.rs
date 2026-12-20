use bevy::{
    asset::io::embedded::EmbeddedAssetRegistry,
    prelude::{App, Plugin},
};
use std::path::{Path, PathBuf};

/// 把已发布引擎的着色器装入游戏资产服务。
pub struct EngineShaders;

impl Plugin for EngineShaders {
    fn build(&self, app: &mut App) {
        use bevy_mmo_avatar::shaders as avatar;
        use bevy_mmo_fx::shaders as fx;
        use bevy_mmo_render::shaders as render;
        use bevy_mmo_terrain::shaders as terrain;
        use bevy_mmo_ui::shaders as ui;

        terrain::configure(terrain::ShaderPaths {
            terrain: "embedded://bevy_mmo_terrain/shaders/terrain.wesl",
            terrain_detail: "embedded://bevy_mmo_terrain/shaders/terrain_detail.wesl",
            terrain_warp: "embedded://bevy_mmo_terrain/shaders/terrain_warp.wesl",
            grass: "embedded://bevy_mmo_terrain/shaders/grass.wesl",
            surface: "embedded://bevy_mmo_terrain/shaders/surface.wesl",
            shadow: "embedded://bevy_mmo_terrain/shaders/shadow.wesl",
        });
        avatar::configure(avatar::ShaderPaths {
            toon: "embedded://bevy_mmo_avatar/shaders/toon.wesl",
            outline: "embedded://bevy_mmo_avatar/shaders/outline.wesl",
            shadow: "embedded://bevy_mmo_avatar/shaders/shadow.wesl",
        });
        fx::configure(fx::ShaderPaths {
            particle: "embedded://bevy_mmo_fx/shaders/particle.wesl",
            prefab_glass: "embedded://bevy_mmo_fx/shaders/prefab_glass.wesl",
            prefab_glow: "embedded://bevy_mmo_fx/shaders/prefab_glow.wesl",
        });
        app.add_plugins((render::ShaderPlugin, bevy_mmo_environment::shaders::ShaderPlugin));
        ui::configure(ui::ShaderPaths { ui_image: "embedded://bevy_mmo_ui/shaders/ui_image.wesl" });

        let registry = app.world().resource::<EmbeddedAssetRegistry>();
        for (uri, source) in [
            terrain::embedded_sources(),
            avatar::embedded_sources(),
            fx::embedded_sources(),
            ui::embedded_sources(),
        ].into_iter().flatten() {
            let asset = uri.strip_prefix("embedded://").expect("引擎着色器须使用嵌入式路径");
            registry.insert_asset(PathBuf::from(asset), Path::new(asset), source.as_bytes().to_vec());
        }
    }
}
