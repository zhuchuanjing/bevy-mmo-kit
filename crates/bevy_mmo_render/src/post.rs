//! 后处理与画质：泛光、色阶、自动曝光、抗锯齿、运动模糊、景深、环境遮蔽、体积雾、阴影、裁剪距离与帧率上限。
//!
//! 画质由游戏侧的界面开关映射成 `Quality`，本模块只按这份状态装卸组件，不认识任何游戏的设置项名称。
use bevy_mmo_terrain::grass::Grass;
use crate::view::{FocusTarget, MainCamera};
use crate::WEBGL2;
use bevy::{
    anti_alias::taa::TemporalAntiAliasing,
    camera::Hdr,
    light::{FogVolume, VolumetricFog, VolumetricLight},
    pbr::{ScreenSpaceAmbientOcclusion, ScreenSpaceAmbientOcclusionQualityLevel},
    post_process::{
        auto_exposure::{AutoExposure, AutoExposurePlugin},
        bloom::{Bloom, BloomCompositeMode, BloomPrefilter},
        dof::{DepthOfField, DepthOfFieldMode},
        effect_stack::Vignette,
        motion_blur::MotionBlur,
    },
    prelude::*,
    render::view::ColorGrading,
    window::{MonitorSelection, PresentMode, WindowMode},
};
use serde::Deserialize;

mod adaptive;
pub use adaptive::{AdaptivePlugin, AdaptiveShadows, EffectLevel};

// 网页端从进入场景的第一帧就跳过这些高开销后处理。
const NATIVE_POST_EFFECTS: bool = !cfg!(target_arch = "wasm32") && !WEBGL2;

#[derive(Component)]
pub struct FogSun(Entity);

pub struct PostPlugin;

impl Plugin for PostPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(target_os = "macos")]
        if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render.add_systems(bevy::render::ExtractSchedule, keep_window_until_render_returns);
        }
        // 卧龙村的光源数量少，Metal 为每个主视图和反射视图单独建表的成本较高。
        // 沿用同一份灯光、分区参数与阴影，在 CPU 上分配光源索引。
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        app.add_systems(PreStartup, |settings: Option<ResMut<bevy::light::cluster::GlobalClusterSettings>>| {
            if let Some(mut settings) = settings {
                settings.gpu_clustering = None;
            }
        });
        if !app.is_plugin_added::<AdaptivePlugin>() {
            app.add_plugins(AdaptivePlugin);
        }
        #[cfg(target_os = "macos")]
        if std::env::var("BEVY_MMO_MAC_RENDER_QOS").as_deref() == Ok("1") {
            crate::mac_render_qos::install(app);
        }
        #[cfg(target_os = "macos")]
        if crate::batch::drawable_enabled() {
            crate::batch::prepare_during_drawable_wait(app);
        }
        // 自动曝光用计算着色器统计直方图与亮度，景深和体积雾要对深度纹理做 textureLoad，
        // 这三项在 WebGL2 的 GLSL 后端都建不出管线，关闭后不再注册。
        if !WEBGL2 {
            app.add_plugins(AutoExposurePlugin);
            #[cfg(all(target_arch = "wasm32", feature = "webgpu-web"))]
            fix_webgpu_auto_exposure(app);
        }
    }
}

// 最后一帧渲染线程清理窗口时，主线程可能正在等待渲染世界归还。
// 在提取阶段留一份引用，等渲染世界回到主线程后再释放 macOS 窗口。
#[cfg(target_os = "macos")]
fn keep_window_until_render_returns(
    exit: bevy::render::Extract<Res<Messages<AppExit>>>,
    windows: bevy::render::Extract<Query<&bevy::window::RawHandleWrapper>>,
    mut retained: Local<Vec<bevy::window::RawHandleWrapper>>,
) {
    if !exit.is_empty() && retained.is_empty() {
        retained.extend(windows.iter().cloned());
    }
}

#[cfg(all(target_arch = "wasm32", feature = "webgpu-web"))]
fn fix_webgpu_auto_exposure(app: &App) {
    use bevy::asset::io::embedded::EmbeddedAssetRegistry;
    use std::path::Path;

    let assets = app.world().resource::<EmbeddedAssetRegistry>();
    let path = Path::new("bevy_post_process/auto_exposure/auto_exposure.wesl");
    let asset = assets.remove_asset(path).expect("Bevy 自动曝光着色器路径已变化");
    let mut shader = std::str::from_utf8(asset.value()).expect("Bevy 自动曝光着色器需要 UTF-8").to_owned();
    // 浏览器的 WGSL 验证要求使用 atomicStore 写入原子直方图计数。
    for (assignment, store) in [
        ("histogram_shared[local_invocation_index] = 0u;", "atomicStore(&histogram_shared[local_invocation_index], 0u);"),
        ("histogram_shared[i] = histogram_sum;", "atomicStore(&histogram_shared[i], histogram_sum);"),
        ("histogram[i] = 0u;", "atomicStore(&histogram[i], 0u);"),
    ] {
        assert_eq!(shader.matches(assignment).count(), 1, "Bevy 自动曝光直方图已变化：{assignment}");
        shader = shader.replacen(assignment, store, 1);
    }
    assets.insert_asset(path.to_owned(), path, shader.into_bytes());
}

#[cfg(target_os = "macos")]
pub fn optimize_motion_blur(app: &App) {
    use bevy::asset::io::embedded::EmbeddedAssetRegistry;
    use std::path::Path;

    let assets = app.world().resource::<EmbeddedAssetRegistry>();
    let path = Path::new("bevy_post_process/motion_blur/motion_blur.wesl");
    let Some(asset) = assets.remove_asset(path) else {
        warn!("Bevy 运动模糊着色器路径已变化");
        return;
    };
    let threshold = "    let has_moved_less_than_a_pixel =\n        dot(this_motion_vector * texture_size, this_motion_vector * texture_size) < 1.0;\n";
    let depth_load = "@if(MULTISAMPLED)\n    let this_depth";
    let old_guard = "if weight_total <= 0.0 || has_moved_less_than_a_pixel {";
    let shader = std::str::from_utf8(asset.value()).ok().and_then(|source| {
        if [threshold, depth_load, old_guard].iter().any(|marker| source.matches(marker).count() != 1) {
            return None;
        }
        // Bevy 对亚像素运动本来就输出中心颜色，提前返回以省去本像素的全部模糊取样。
        let early = format!("{threshold}    if has_moved_less_than_a_pixel {{\n        return base_color;\n    }}\n\n{depth_load}");
        Some(source
            .replacen(threshold, "", 1)
            .replacen(depth_load, &early, 1)
            .replacen(old_guard, "if weight_total <= 0.0 {", 1))
    });
    if shader.is_none() {
        warn!("Bevy 运动模糊着色器入口已变化");
    }
    assets.insert_asset(path.to_owned(), path, shader.map_or_else(|| asset.value().to_vec(), String::into_bytes));
}

/// 地图给出的后处理参数。
#[derive(Deserialize, Resource)]
#[serde(rename_all = "PascalCase")]
pub struct Lighting {
    threshold: f32,
    bright_offset: f32,
    light_isolation: f32,
    blue_shift: f32,
    middle_grey: f32,
    expose: f32,
    min_lum: f32,
    max_lum: f32,
}

impl Lighting {
    pub fn glow(&self) -> Bloom {
        // 旧版在 gamma 空间筛选亮部，Bevy 在 HDR 线性空间卷积。
        Bloom {
            intensity: 0.45 / self.light_isolation,
            prefilter: BloomPrefilter { threshold: self.threshold.powf(2.2), threshold_softness: self.bright_offset },
            composite_mode: BloomCompositeMode::Additive,
            ..Bloom::NATURAL
        }
    }

    pub fn grading(&self) -> ColorGrading {
        let mut grading = ColorGrading::default();
        grading.global.exposure = (self.expose * self.middle_grey).log2() * 0.35;
        grading.global.post_saturation = 0.97;
        grading.shadows.saturation = 1. - self.blue_shift * 0.15;
        grading.midtones.contrast = 1.035;
        grading.highlights.gain = 0.94;
        grading
    }

    fn exposure(&self) -> AutoExposure {
        AutoExposure { range: -self.min_lum..=self.max_lum * 0.25, speed_brighten: 1.4, speed_darken: 2., ..default() }
    }
}

/// 当前画质。游戏侧的界面开关、滑块和命令行选项映射成这一份状态。
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct Quality {
    pub bloom: bool,
    pub antialiasing: bool,
    pub motion_blur: bool,
    pub auto_exposure: bool,
    pub volumetric_fog: bool,
    pub ground_detail: bool,
    pub depth_of_field: bool,
    pub fullscreen: bool,
    pub vsync: bool,
    pub show_fps: bool,
    /// 阴影贴图分辨率档位，0 到 1。
    pub shadow: f32,
    /// 远裁剪距离档位，0 到 1。
    pub culling_distance: f32,
    /// 贴图偏移档位，0 到 1。
    pub texture_quality: f32,
    /// 帧率上限，`None` 表示不限。
    pub max_fps: Option<f32>,
}

impl Default for Quality {
    fn default() -> Self {
        Self {
            bloom: true,
            antialiasing: true,
            motion_blur: true,
            auto_exposure: true,
            volumetric_fog: true,
            ground_detail: true,
            depth_of_field: true,
            fullscreen: false,
            vsync: true,
            show_fps: false,
            shadow: 1.,
            culling_distance: 1.,
            texture_quality: 1.,
            max_fps: None,
        }
    }
}

/// 给主相机和太阳装上后处理组件，并登记地图的后处理参数。
pub fn prepare(commands: &mut Commands, camera: Entity, sun: Entity, lighting: Lighting) {
    commands.entity(camera).insert((
        Hdr,
        Vignette { intensity: 0.19, radius: 0.82, ..default() },
    ));
    #[cfg(not(feature = "webgl-web"))]
    commands.entity(camera).insert(bevy::anti_alias::contrast_adaptive_sharpening::ContrastAdaptiveSharpening::default());
    if NATIVE_POST_EFFECTS {
        commands.entity(camera).insert((
            FogSun(sun),
            VolumetricFog { ambient_intensity: 0.035, step_count: 32, jitter: 0.5, ..default() },
        ));
        commands.entity(sun).insert(VolumetricLight);
        commands.spawn((
            FogVolume {
                fog_color: Color::srgb(0.89, 0.94, 1.),
                light_tint: Color::srgb(1., 0.89, 0.72),
                density_factor: 0.004,
                absorption: 0.17,
                scattering: 0.32,
                scattering_asymmetry: 0.56,
                ..default()
            },
            Transform::from_scale(Vec3::splat(105.)),
        ));
    }
    commands.insert_resource(lighting);
}

/// 不装载后处理时单独调度。完整的 sync 已包括这一步。
pub fn sync_view(
    quality: Res<Quality>,
    level: Option<Res<EffectLevel>>,
    projection: Single<&mut Projection, With<MainCamera>>,
    grass: Query<&mut Visibility, With<MeshMaterial3d<Grass>>>,
) {
    apply_view(quality, level, projection, grass, false);
}

fn apply_view(
    quality: Res<Quality>,
    level: Option<Res<EffectLevel>>,
    mut projection: Single<&mut Projection, With<MainCamera>>,
    mut grass: Query<&mut Visibility, With<MeshMaterial3d<Grass>>>,
    lighting_changed: bool,
) -> Option<(EffectLevel, Quality)> {
    if !lighting_changed && !quality.is_changed() && !projection.is_added() && !level.as_ref().is_some_and(|v| v.is_changed()) {
        return None;
    }
    let level = level.as_deref().copied().unwrap_or_default();
    let effective = level.apply(*quality);
    let far = 80. + 220. * effective.culling_distance;
    if let Projection::Perspective(p) = &mut **projection {
        p.far = far;
    }
    if quality.is_changed() {
        let visibility = if effective.ground_detail { Visibility::Inherited } else { Visibility::Hidden };
        for mut current in &mut grass {
            current.set_if_neq(visibility);
        }
    }
    Some((level, effective))
}

/// 按当前画质装卸主相机、太阳、阴影、草簇和窗口上的组件。
pub fn sync(
    mut commands: Commands,
    quality: Res<Quality>,
    level: Option<Res<EffectLevel>>,
    lighting: Res<Lighting>,
    camera: Single<(Entity, Option<&FogSun>), With<MainCamera>>,
    projection: Single<&mut Projection, With<MainCamera>>,
    mut shadows: ResMut<bevy::light::DirectionalLightShadowMap>,
    grass: Query<&mut Visibility, With<MeshMaterial3d<Grass>>>,
    mut window: Single<&mut Window>,
    device: Option<Res<bevy::render::renderer::RenderDevice>>,
    mut sharpening: Query<&mut bevy::anti_alias::contrast_adaptive_sharpening::ContrastAdaptiveSharpening>,
) {
    let Some((level, quality)) = apply_view(quality, level, projection, grass, lighting.is_changed()) else {
        return;
    };
    let (id, sun) = camera.into_inner();
    let mut camera = commands.entity(id);
    shadows.size = level.shadow_size(quality.shadow);
    camera.insert(bevy::render::camera::MipBias(1.75 - 2. * quality.texture_quality));
    if quality.bloom {
        camera.insert(lighting.glow());
    } else {
        camera.remove::<Bloom>();
    }
    // WebGL2 缺少时域抗锯齿所需的运动矢量，使用同一画质开关控制 FXAA。
    if WEBGL2 {
        use bevy::anti_alias::fxaa::Fxaa;
        if quality.antialiasing {
            camera.insert_if_new(Fxaa::default());
        } else {
            camera.remove::<Fxaa>();
        }
    } else {
        if quality.antialiasing {
            camera.insert(TemporalAntiAliasing::default());
        } else {
            camera.remove::<(TemporalAntiAliasing, bevy::render::camera::TemporalJitter)>();
        }
        if quality.auto_exposure {
            camera.insert(lighting.exposure());
        } else {
            camera.remove::<AutoExposure>();
        }
    }
    if let Ok(mut sharp) = sharpening.get_mut(id) {
        sharp.enabled = level.sharpening();
    }
    if !WEBGL2 && !quality.antialiasing && !(NATIVE_POST_EFFECTS && quality.motion_blur) {
        camera.remove::<bevy::core_pipeline::prepass::MotionVectorPrepass>();
    }
    if NATIVE_POST_EFFECTS {
        if quality.motion_blur {
            camera.insert(MotionBlur { shutter_angle: 0.12, samples: 4 });
        } else {
            camera.remove::<MotionBlur>();
        }
        // 只换环境遮蔽的采样档，避免运行中更换每个场景材质的着色器变体。
        let quality_level = if level.reduced() {
            ScreenSpaceAmbientOcclusionQualityLevel::Low
        } else {
            ScreenSpaceAmbientOcclusionQualityLevel::default()
        };
        let storage = device.as_ref().map_or(0, |d| d.limits().max_storage_textures_per_shader_stage);
        if level.ambient_occlusion(storage) {
            camera.insert(ScreenSpaceAmbientOcclusion { radius: 0.65, quality_level, ..default() });
        } else {
            // 水面、天气和接触阴影仍需深度，只有 SSAO 使用法线。
            camera.remove::<(ScreenSpaceAmbientOcclusion, bevy::core_pipeline::prepass::NormalPrepass)>();
        }
    }
    camera.insert(if quality.auto_exposure { lighting.grading() } else { ColorGrading::default() });
    // Bevy 0.20 在没有体积光源时，遍历仍带 VolumetricFog 的相机清理渲染世界。
    // 仅从相机移除组件会留下上一帧的体积光管线，关闭后仍在绘制。
    if let Some(sun) = sun {
        if quality.volumetric_fog {
            commands.entity(sun.0).insert(VolumetricLight);
        } else {
            commands.entity(sun.0).remove::<VolumetricLight>();
        }
    }
    let mode = if quality.fullscreen { WindowMode::BorderlessFullscreen(MonitorSelection::Current) } else { WindowMode::Windowed };
    if window.mode != mode {
        window.mode = mode;
    }
    let present = if quality.vsync { PresentMode::AutoVsync } else { PresentMode::AutoNoVsync };
    if window.present_mode != present {
        window.present_mode = present;
    }
}

// Bevy 的散景采样半径为 round(弥散圆直径 / 2)。把角色身后 6 米内
// 的直径控制在一像素以下，防止拉近镜头时将对话人物和近处地面一起虚化。
pub fn actor_aperture(distance: f32, fov: f32, pixels: u32, sensor: f32) -> f32 {
    let height = 2. * distance * (fov * 0.5).tan();
    let depth = 6.;
    let diameter = 0.9;
    let aperture = sensor * pixels as f32 * (distance / height) * (depth / (distance + depth))
        / ((height - sensor).max(f32::EPSILON) * diameter);
    aperture.max(2.8)
}

/// 景深跟随角色，并把体积雾块移到角色周围。
pub fn focus(
    quality: Res<Quality>,
    level: Option<Res<EffectLevel>>,
    mut commands: Commands,
    target: Single<(&Transform, &FocusTarget)>,
    camera: Single<(Entity, &Transform, &Camera, &Projection, Option<&mut DepthOfField>), With<MainCamera>>,
    mut mist: Single<&mut Transform, (With<FogVolume>, Without<FocusTarget>, Without<MainCamera>)>,
) {
    if !NATIVE_POST_EFFECTS {
        return;
    }
    let (id, tf, camera, projection, dof) = camera.into_inner();
    let (player, focus) = target.into_inner();
    mist.translation = player.translation;
    if !level.as_deref().copied().unwrap_or_default().apply(*quality).depth_of_field {
        if dof.is_some() {
            commands.entity(id).remove::<DepthOfField>();
        }
        return;
    }
    let Projection::Perspective(perspective) = projection else { return };
    let Some(size) = camera.physical_viewport_size() else { return };
    // 和相机跟随共用注视点，景深按相机前向深度计算。遮挡拉近时采用实际机位。
    let target = player.translation + Vec3::Y * focus.height;
    let distance = tf.forward().dot(target - tf.translation).max(perspective.near);
    let mut lens = DepthOfField {
        mode: DepthOfFieldMode::Bokeh,
        focal_distance: distance,
        max_circle_of_confusion_diameter: 3.,
        ..default()
    };
    lens.aperture_f_stops = actor_aperture(distance, perspective.fov, size.y, lens.sensor_height);
    if let Some(mut current) = dof {
        if current.focal_distance != distance || current.aperture_f_stops != lens.aperture_f_stops {
            *current = lens;
        }
    } else {
        commands.entity(id).insert(lens);
    }
}

/// 帧率显示。关闭时移除已显示的文本。
pub fn framerate(
    quality: Res<Quality>,
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut last: Local<(u32, f32)>,
    mut display: Local<Option<Entity>>,
    mut labels: Query<&mut Text>,
) {
    if !quality.show_fps {
        if let Some(e) = display.take() {
            commands.entity(e).despawn();
        }
        return;
    }
    let id = *display.get_or_insert_with(|| {
        commands
            .spawn((
                Text::new("FPS"),
                TextShadow::default(),
                Node { position_type: PositionType::Absolute, top: px(8), left: percent(48), ..default() },
                GlobalZIndex(200),
                Pickable::IGNORE,
            ))
            .id()
    });
    last.0 += 1;
    last.1 += time.delta_secs();
    if last.1 > 0.5
        && let Ok(mut text) = labels.get_mut(id)
    {
        text.0 = format!("{:.1} FPS", last.0 as f32 / last.1);
        *last = (0, 0.);
    }
}

/// 帧率上限。网页端交给 winit 的低功耗更新间隔，原生端在帧间补足剩余时间。
pub fn limit_frames(
    quality: Res<Quality>,
    #[cfg(target_arch = "wasm32")] mut winit: ResMut<bevy::winit::WinitSettings>,
    #[cfg(not(target_arch = "wasm32"))] mut last: Local<Option<std::time::Instant>>,
) {
    #[cfg(target_arch = "wasm32")]
    {
        use bevy::winit::UpdateMode;
        if !quality.is_changed() {
            return;
        }
        winit.focused_mode = match quality.max_fps {
            Some(fps) => UpdateMode::reactive_low_power(std::time::Duration::from_secs_f32(1. / fps)),
            None => UpdateMode::Continuous,
        };
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::time::{Duration, Instant};
        let Some(fps) = quality.max_fps else {
            *last = None;
            return;
        };
        if let Some(prev) = *last
            && let Some(wait) = Duration::from_secs_f32(1. / fps).checked_sub(prev.elapsed())
        {
            std::thread::sleep(wait);
        }
        *last = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_actor_focus_keeps_distant_blur() {
        let sensor = DepthOfField::default().sensor_height;
        let fov = 0.83_f32;
        for pixels in [720, 1080, 1440, 2160] {
            for distance in [0.3, 1.2, 2., 4., 8., 15.] {
                let aperture = actor_aperture(distance, fov, pixels, sensor);
                let h = 2. * distance * (fov * 0.5).tan();
                let coc = |delta: f32| sensor / (aperture * h * (h - sensor)) * delta * distance / (distance + delta) * pixels as f32;
                assert!(aperture.is_finite() && aperture >= 2.8);
                assert!(coc(6.) < 1.);
                if distance == 1.2 {
                    assert!(coc(60.) > 1.);
                }
            }
        }
        assert_eq!(actor_aperture(8., fov, 720, sensor), 2.8);
    }

    #[test]
    fn lighting_maps_original_values_to_bloom_and_grading() {
        // 卧龙村 post.json 的原值，另有 BlueShiftOffset 和 BrightAdd 两个本模块不用的字段。
        let lighting: Lighting = serde_json::from_str(
            r#"{"Expose":5.25,"MiddleGrey":0.235,"MinLum":0.2599999,"MaxLum":1.0,"BrightOffset":0.4700005,"LightIsolation":5.645,"BlueShift":0.5200005,"BlueShiftOffset":0.2549999,"Threshold":0.5999996,"BrightAdd":5.0}"#,
        )
        .unwrap();
        let glow = lighting.glow();
        assert!((glow.intensity - 0.45 / 5.645).abs() < 1e-6);
        assert!((glow.prefilter.threshold - 0.5999996f32.powf(2.2)).abs() < 1e-5);
        assert!((glow.prefilter.threshold_softness - 0.4700005).abs() < 1e-6);
        assert_eq!(glow.composite_mode, BloomCompositeMode::Additive);
        let grading = lighting.grading();
        assert!((grading.global.exposure - (5.25 * 0.235f32).log2() * 0.35).abs() < 1e-6);
        assert!((grading.shadows.saturation - (1. - 0.5200005 * 0.15)).abs() < 1e-6);
        assert_eq!(lighting.exposure().range, -0.2599999..=0.25);
    }
}
