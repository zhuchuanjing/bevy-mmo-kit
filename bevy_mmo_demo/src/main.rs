//! 卧龙村离线演示。世界环境按十倍速运行，人物动作、镜头和物理帧保持实时。
mod cast;
mod climate;
mod hud;
mod river;
mod route;
mod sound;
mod tour;
mod village;

use bevy::{
    core_pipeline::{prepass::DepthPrepass, tonemapping::Tonemapping},
    prelude::*,
    window::WindowResolution,
};
use bevy_mmo_kit::{
    EngineShaders,
    benchmark::{self, Benchmark},
    environment::{self, EnvironmentFrame, EnvironmentMain, EnvironmentView, FogBaseline, SceneSun},
    grass::Grass,
    post, post_fog,
    scene::{ExtendedTerrain, TerrainMaterial},
    surface::Surface,
    view::{FocusTarget, MainCamera},
    water::WaterPlugin,
    world_environment::{EnvironmentRain, EnvironmentSky},
};
use std::path::PathBuf;
use village::{AssetRoot, Village};

fn main() {
    let beside = std::env::current_exe().unwrap().parent().unwrap().join("assets");
    let bundle = beside.parent().unwrap().join("../Resources/assets");
    let root =
        [beside, bundle, PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets")].into_iter().find(|path| path.join("map.json").is_file()).expect("缺少卧龙村 assets/map.json");
    let seed = std::env::var("WOLONG_SEED").map_or_else(|_| fastrand::u64(..), |v| v.parse().expect("WOLONG_SEED 需要无符号整数"));
    let bench = Benchmark::from_args();
    let (width, height) = bench.as_ref().map_or((1280, 720), Benchmark::size);
    let offscreen = bench.is_some() && std::env::args().any(|arg| arg == "--benchmark-offscreen");
    let mut app = App::new();
    let mut plugins = DefaultPlugins.set(AssetPlugin { file_path: root.to_string_lossy().into_owned(), ..default() }).set(WindowPlugin {
        primary_window: Some(Window { title: "卧龙村 · Bevy MMO Kit".into(), resolution: WindowResolution::new(width, height).with_scale_factor_override(1.), ..default() }),
        ..default()
    });
    if offscreen {
        plugins = plugins.disable::<bevy::winit::WinitPlugin>();
        app.add_plugins(bevy::app::ScheduleRunnerPlugin::run_loop(std::time::Duration::ZERO))
            .add_systems(PostStartup, bevy_mmo_kit::capture::setup_capture_target)
            .add_systems(PostUpdate, bevy_mmo_kit::capture::bind_capture_target.before(bevy::camera::CameraUpdateSystems));
    }
    app.add_plugins(plugins)
        .add_plugins((
            EngineShaders,
            bevy_mmo_kit::original_astc::OriginalAstc,
            bevy_mmo_kit::lod::LodPlugin,
            WaterPlugin,
            post::PostPlugin,
            MaterialPlugin::<TerrainMaterial>::default(),
            MaterialPlugin::<ExtendedTerrain>::default(),
            MaterialPlugin::<Grass>::default(),
            MaterialPlugin::<Surface>::default(),
            MaterialPlugin::<EnvironmentSky>::default(),
            MaterialPlugin::<EnvironmentRain>::default(),
        ))
        .insert_resource(post::Quality::default())
        .insert_resource(AssetRoot(root))
        .insert_resource(climate::Forecast::new(seed))
        .init_resource::<EnvironmentFrame>()
        .init_resource::<tour::Tour>()
        .init_resource::<cast::Stride>()
        .init_resource::<sound::Settings>()
        .add_systems(Last, (sound::weather, sound::music, sound::balance).chain())
        .add_systems(Startup, (village::load, setup, village::spawn, cast::spawn, river::prepare, hud::setup, tour::caption).chain())
        .add_systems(PostUpdate, bevy_mmo_kit::scene::bind_weather_roof.before(bevy::asset::AssetEventSystems))
        .add_systems(
            Update,
            (
                cast::animate.after(tour::move_camera),
                cast::vegetation.after(cast::animate).after(climate::ground),
                climate::update,
                climate::ground.after(tour::move_camera),
                (post::sync, tour::move_camera.after(climate::update), post::focus, river::update).chain(),
                environment::render.after(climate::update).after(tour::move_camera),
                (climate::zone, environment::apply_fog).chain().after(tour::move_camera),
                tour::status.after(climate::update),
                hud::update.after(tour::move_camera),
            ),
        );
    post_fog::optimize_shader(&app, false);
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        use bevy::render::{
            RenderApp, RenderStartup,
            batching::gpu_preprocessing::{GpuPreprocessingMode, GpuPreprocessingSupport},
            init_gpu_resource,
        };
        app.sub_app_mut(RenderApp).insert_resource(GpuPreprocessingSupport { max_supported_mode: GpuPreprocessingMode::None }).add_systems(
            RenderStartup,
            (|mut mode: ResMut<GpuPreprocessingSupport>| {
                mode.max_supported_mode = GpuPreprocessingMode::None;
            })
            .after(init_gpu_resource::<GpuPreprocessingSupport>),
        );
    }
    if let Some(dir) = std::env::var_os("WOLONG_CAPTURE_DIR") {
        app.insert_resource(tour::CaptureDir(PathBuf::from(dir))).add_systems(Last, (tour::capture, inspect_effects, sound::trace));
    }
    if let Some(bench) = bench {
        app.insert_resource(bench).add_systems(Last, benchmark::collect);
    }
    app.run();
}

fn setup(mut commands: Commands, village: Res<Village>) {
    let initial = bevy_mmo_kit::sky_fog::SceneFog::read(&village.read("camera.bin")).expect("缺少卧龙村场景雾").baseline();
    let zones = serde_json::from_slice(&village.read("area-fog.json")).expect("卧龙村区域雾表损坏");
    commands.insert_resource(FogBaseline(initial));
    commands.insert_resource(bevy_mmo_kit::area_fog::AreaFog::new(village.read("audio/1.bin"), zones, initial).expect("卧龙村分区图损坏"));
    let sun = commands
        .spawn((
            SceneSun,
            DirectionalLight { shadow_maps_enabled: true, contact_shadows_enabled: true, illuminance: 12000., ..default() },
            bevy::light::CascadeShadowConfigBuilder { num_cascades: 3, first_cascade_far_bound: 10., maximum_distance: 65., ..default() }.build(),
        ))
        .id();
    let camera = commands
        .spawn((
            Camera3d::default(),
            MainCamera,
            EnvironmentMain,
            EnvironmentView,
            IsDefaultUiCamera,
            Msaa::Off,
            Tonemapping::SomewhatBoringDisplayTransform,
            DistanceFog::default(),
            Projection::Perspective(PerspectiveProjection { fov: 0.78, near: 0.2, far: 300., ..default() }),
            DepthPrepass,
            bevy::pbr::ContactShadows { linear_steps: 4, length: 0.16, thickness: 0.045 },
        ))
        .id();
    commands.spawn((FocusTarget { height: 0. }, Transform::default()));
    let lighting = serde_json::from_slice(&village.read("post.json")).expect("post.json 光照参数错误");
    post::prepare(&mut commands, camera, sun, lighting);
}

// 抓帧时核对渲染组件，画质请求和临时生效档位分别记录。
fn inspect_effects(
    camera: Single<
        (
            Has<bevy::anti_alias::taa::TemporalAntiAliasing>,
            Has<bevy::post_process::bloom::Bloom>,
            Has<bevy::post_process::dof::DepthOfField>,
            Has<bevy::post_process::motion_blur::MotionBlur>,
            Has<bevy::post_process::auto_exposure::AutoExposure>,
            Has<bevy::pbr::ScreenSpaceAmbientOcclusion>,
            Has<bevy::light::VolumetricFog>,
            Has<bevy::pbr::ContactShadows>,
        ),
        With<MainCamera>,
    >,
    sun: Single<(&DirectionalLight, Has<bevy::light::VolumetricLight>), With<SceneSun>>,
    resolution: Res<bevy::light::DirectionalLightShadowMap>,
    mut previous: Local<Option<([bool; 9], usize)>>,
) {
    let (taa, bloom, dof, blur, exposure, ssao, fog, contact) = *camera;
    let active = ([taa, bloom, dof, blur, exposure, ssao, fog && sun.1, contact, sun.0.shadow_maps_enabled], resolution.size);
    if *previous != Some(active) {
        println!("画质实挂 抗锯齿 泛光 景深 运动模糊 自动曝光 SSAO 体积光 接触阴影 级联阴影 {:?} 阴影图 {}", active.0, active.1);
        *previous = Some(active);
    }
}
