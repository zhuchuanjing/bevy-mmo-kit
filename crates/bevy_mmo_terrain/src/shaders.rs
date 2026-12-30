//! 引擎着色器的资源路径。
//!
//! Bevy 的 `Material::fragment_shader` 是静态方法，取不到实例数据，因此着色器路径只能
//! 在启动时登记一次，之后所有材质共用同一份。默认路径沿用本仓库的资源目录；外部项目
//! 在启动时调用 `configure` 换成自己的路径即可。
use bevy::log::warn;
use std::sync::OnceLock;

/// 引擎用到的着色器资源路径。
///
/// 路径是资源服务器里的相对路径，外部项目按自己的资源目录改写即可。
#[derive(Clone, Copy, Debug)]
pub struct ShaderPaths {
    /// 地表主着色器。
    pub terrain: &'static str,
    /// 地表明细预览着色器。
    pub terrain_detail: &'static str,
    /// 坡面拉伸预览着色器。
    pub terrain_warp: &'static str,
    /// 草簇与树冠着色器。
    pub grass: &'static str,
    /// 通用表面着色器。
    pub surface: &'static str,
    /// 阴影预通道着色器。
    pub shadow: &'static str,
}

impl Default for ShaderPaths {
    fn default() -> Self {
        Self {
            terrain: "shaders/terrain.wesl",
            terrain_detail: "shaders/terrain_detail.wesl",
            terrain_warp: "shaders/terrain_warp.wesl",
            grass: "shaders/grass.wesl",
            surface: "shaders/surface.wesl",
            shadow: "shaders/shadow.wesl",
        }
    }
}

static PATHS: OnceLock<ShaderPaths> = OnceLock::new();

/// 登记着色器路径。必须在创建材质前调用；重复调用以第一次为准。
pub fn configure(paths: ShaderPaths) {
    if PATHS.set(paths).is_err() {
        warn!("着色器路径已经登记过，忽略后一次设置");
    }
}

/// 当前生效的着色器路径。
pub fn paths() -> &'static ShaderPaths {
    PATHS.get_or_init(ShaderPaths::default)
}

/// crate 内置的着色器源码。调用方把它注册进资源服务器，就不用自己复制文件。
pub fn embedded_sources() -> Vec<(&'static str, &'static str)> {
    vec![
        (paths().terrain, include_str!("../shaders/terrain.wesl")),
        (paths().terrain_detail, include_str!("../shaders/terrain_detail.wesl")),
        (paths().terrain_warp, include_str!("../shaders/terrain_warp.wesl")),
        (paths().grass, include_str!("../shaders/grass.wesl")),
        (paths().surface, include_str!("../shaders/surface.wesl")),
        (paths().shadow, include_str!("../shaders/shadow.wesl")),
    ]
}

/// 把内置着色器注册成嵌入式资源。加进应用插件组即可。
pub struct TerrainShaderPlugin;

impl bevy::prelude::Plugin for TerrainShaderPlugin {
    fn build(&self, app: &mut bevy::prelude::App) {
        use bevy::{asset::AssetEventSystems, prelude::{IntoScheduleConfigs, PostUpdate}};
        let upload = crate::grass::upload_contacts.before(AssetEventSystems);
        #[cfg(feature = "ground-weather")]
        let upload = upload.after(crate::scene::bind_weather_roof);
        app.add_systems(PostUpdate, upload);
        let registry = app.world().resource::<bevy::asset::io::embedded::EmbeddedAssetRegistry>();
        for (path, source) in embedded_sources() {
            let path = path.strip_prefix("embedded://").unwrap_or(path);
            registry.insert_asset(std::path::PathBuf::from(path), std::path::Path::new(path), source.as_bytes().to_vec());
        }
    }
}
