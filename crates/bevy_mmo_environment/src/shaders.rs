//! 着色器的资源路径。
//!
//! Bevy 的 `Material::fragment_shader` 是静态方法，取不到实例数据，因此着色器路径只能
//! 在启动时登记一次，之后所有材质共用同一份。`ShaderPlugin` 安装内置着色器，
//! 外部项目也可在启动时调用 `configure` 换成自己的路径。
use bevy::log::warn;
use std::sync::OnceLock;

/// 本 crate 用到的着色器资源路径。
///
/// 路径是资源服务器里的相对路径，外部项目按自己的资源目录改写即可。
#[derive(Clone, Copy, Debug)]
pub struct ShaderPaths {
    /// environment_sky 着色器。
    pub environment_sky: &'static str,
    /// environment_rain 着色器。
    pub environment_rain: &'static str,
}

impl Default for ShaderPaths {
    fn default() -> Self {
        Self {
            environment_sky: "shaders/environment_sky.wesl",
            environment_rain: "shaders/environment_rain.wesl",
        }
    }
}

static PATHS: OnceLock<ShaderPaths> = OnceLock::new();

const EMBEDDED: ShaderPaths = ShaderPaths {
    environment_sky: "embedded://bevy_mmo_environment/shaders/environment_sky.wesl",
    environment_rain: "embedded://bevy_mmo_environment/shaders/environment_rain.wesl",
};
const GROUND: &str = "embedded://bevy_mmo_environment/shaders/ground_weather.wesl";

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
    sources(*paths())
}

fn sources(paths: ShaderPaths) -> Vec<(&'static str, &'static str)> {
    vec![
        (paths.environment_sky, include_str!("../shaders/environment_sky.wesl")),
        (paths.environment_rain, include_str!("../shaders/environment_rain.wesl")),
        (GROUND, include_str!("../shaders/ground_weather.wesl")),
    ]
}

/// 把内置着色器注册成嵌入式资源。加进应用插件组即可。
pub struct ShaderPlugin;

impl bevy::prelude::Plugin for ShaderPlugin {
    fn build(&self, app: &mut bevy::prelude::App) {
        PATHS.get_or_init(|| EMBEDDED);
        let registry = app.world().resource::<bevy::asset::io::embedded::EmbeddedAssetRegistry>();
        for (uri, source) in sources(EMBEDDED) {
            let path = uri.strip_prefix("embedded://").expect("内置着色器须使用嵌入路径");
            registry.insert_asset(std::path::PathBuf::from(path), std::path::Path::new(path), source.as_bytes().to_vec());
        }
        // WESL 的跨包导入需要着色器渲染资产显式持有。
        let ground = app.world().resource::<bevy::asset::AssetServer>().load::<bevy::shader::Shader>(GROUND);
        app.insert_resource(GroundShader { _handle: ground });
    }
}

#[derive(bevy::prelude::Resource)]
struct GroundShader {
    _handle: bevy::prelude::Handle<bevy::shader::Shader>,
}

#[test]
fn environment_shaders_are_readable_from_the_embedded_source() {
    use bevy::{asset::{AssetApp, AssetPlugin, AssetServer}, prelude::*, shader::Shader, tasks::block_on};
    use std::path::Path;

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Shader>()
        .add_plugins(ShaderPlugin);
    let server = app.world().resource::<AssetServer>();
    let source = server.get_source("embedded").unwrap();
    for (uri, expected) in sources(*paths()) {
        let path = Path::new(uri.strip_prefix("embedded://").unwrap());
        let mut bytes = Vec::new();
        block_on(async {
            let mut reader = source.reader().read(path).await.unwrap();
            reader.read_to_end(&mut bytes).await.unwrap();
        });
        assert_eq!(bytes, expected.as_bytes(), "{uri}");
    }
}
