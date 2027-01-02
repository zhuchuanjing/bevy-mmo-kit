//! 只按主视图实际帧时调整临时效果，不改写游戏保存的画质。
use super::{MainCamera, NATIVE_POST_EFFECTS, Quality};
use bevy::{
    prelude::*,
    window::{PrimaryWindow, WindowOccluded},
};

/// 仅采样主视图。使用自有后处理的游戏可单独注册，PostPlugin 已包含它。
pub struct AdaptivePlugin;

impl Plugin for AdaptivePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Quality>()
            .init_resource::<EffectLevel>()
            .add_observer(grass_added)
            .add_systems(PreUpdate, measure)
            .add_systems(PostUpdate, shadows);
        #[cfg(not(target_arch = "wasm32"))]
        app.add_systems(PreStartup, initial_level);
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        app.add_systems(PreStartup, background_pacing)
            .add_systems(Last, window_stats.run_if(resource_exists::<bevy::winit::WinitSettings>));
    }
}

// 只调整桌面游戏的默认失焦节奏。焦点事件由窗口循环立即处理，网络和模拟继续推进。
// 保留基准的连续模式、宿主自定节奏和无窗口离屏运行。
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn background_pacing(settings: Option<ResMut<bevy::winit::WinitSettings>>) {
    use bevy::winit::{UpdateMode, WinitSettings};
    if let Some(mut settings) = settings
        && settings.unfocused_mode == WinitSettings::game().unfocused_mode
    {
        settings.unfocused_mode = UpdateMode::reactive_low_power(std::time::Duration::from_millis(100));
    }
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
#[derive(Default)]
struct WindowStats {
    focused: Option<bool>,
    elapsed: f64,
    frames: u32,
    late: u32,
    longest: f64,
}

// 只记原生窗口的实际帧间隔，焦点变化后重新计数，避免用后台等待解释前台卡顿。
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn window_stats(
    time: Res<Time<Real>>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut stats: Local<WindowStats>,
) {
    let focused = Some(window.focused);
    if stats.focused != focused {
        *stats = WindowStats { focused, ..default() };
        return;
    }
    let dt = time.delta_secs_f64();
    stats.elapsed += dt;
    stats.frames += 1;
    stats.late += u32::from(dt > 0.05);
    stats.longest = stats.longest.max(dt);
    if stats.elapsed >= 15. {
        info!("窗口帧时 {} {}×{} {:.1} FPS，超过 50ms {}/{}，最长 {:.1}ms",
            if window.focused { "前台" } else { "后台" }, window.physical_width(), window.physical_height(),
            f64::from(stats.frames) / stats.elapsed, stats.late, stats.frames, stats.longest * 1000.);
        *stats = WindowStats { focused, ..default() };
    }
}

// 只处理分区新加载的草簇。地表细节关闭时也无需逐帧扫描整张地图。
fn grass_added(
    event: On<Add<MeshMaterial3d<super::Grass>>>,
    quality: Res<Quality>,
    mut grass: Query<&mut Visibility>,
) {
    if !quality.ground_detail && let Ok(mut current) = grass.get_mut(event.entity) {
        current.set_if_neq(Visibility::Hidden);
    }
}

/// 仅在确实拥有阴影的主光源上标记，保留场景和硬件给出的上限。
#[derive(Component)]
pub struct AdaptiveShadows {
    pub contact: bool,
}

fn shadows(
    level: Res<EffectLevel>,
    quality: Res<Quality>,
    mut map: Option<ResMut<bevy::light::DirectionalLightShadowMap>>,
    mut lights: Query<(Ref<AdaptiveShadows>, &mut DirectionalLight)>,
) {
    for (ceiling, mut light) in &mut lights {
        if !level.is_changed() && !quality.is_changed() && !ceiling.is_changed() && !light.is_added() {
            continue;
        }
        let contact = ceiling.contact && !crate::WEBGL2 && level.contact_shadows();
        if light.contact_shadows_enabled != contact || light.shadow_maps_enabled != level.dynamic_shadows() {
            light.contact_shadows_enabled = contact;
            light.shadow_maps_enabled = level.dynamic_shadows();
        }
        let size = level.shadow_size(quality.shadow);
        if let Some(map) = map.as_mut() && map.size != size {
            map.size = size;
        }
    }
}

#[derive(Resource, Default, Clone, Copy)]
struct Start(EffectLevel);

#[cfg(not(target_arch = "wasm32"))]
fn initial_level(
    mut commands: Commands,
    adapter: Option<Res<bevy::render::renderer::RenderAdapterInfo>>,
    device: Option<Res<bevy::render::renderer::RenderDevice>>,
) {
    let (Some(adapter), Some(device)) = (adapter, device) else { return };
    let storage = device.limits().max_storage_textures_per_shader_stage;
    let initial = EffectLevel::initial(adapter.device_type, storage);
    info!("显卡 {} {:?}，每阶段存储纹理上限 {}，起始减负档 {}", adapter.name, adapter.device_type, storage, initial.0);
    commands.insert_resource(Start(initial));
}

#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectLevel(u8);

impl EffectLevel {
    pub(super) fn reduced(self) -> bool {
        self.0 != 0
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn initial(kind: wgpu_types::DeviceType, storage: u32) -> Self {
        use wgpu_types::DeviceType;
        Self(match kind {
            DeviceType::Cpu => 5,
            DeviceType::VirtualGpu => 3,
            _ if storage < 5 => 2,
            DeviceType::IntegratedGpu => 1,
            _ => 0,
        })
    }

    pub fn reflection_enabled(self) -> bool { self.0 < 4 }

    pub fn reflection_size(self, size: UVec2) -> UVec2 {
        match self.0 {
            2 => size * 3 / 4,
            3 => size * 2 / 3,
            _ => size,
        }
    }

    pub fn contact_shadows(self) -> bool { self.0 < 3 }
    pub fn dynamic_shadows(self) -> bool { self.0 < 5 }
    pub fn sharpening(self) -> bool { self.0 < 5 }
    pub fn ambient_occlusion(self, storage: u32) -> bool {
        NATIVE_POST_EFFECTS && self.0 < 4 && storage >= 5
    }

    pub fn shadow_size(self, selected: f32) -> usize {
        if self.0 >= 3 || selected < 0.33 { 512 }
        else if self.0 >= 2 || selected < 0.67 { 1024 }
        else { 2048 }
    }

    /// 从玩家选择的上限计算本档效果，不写回设置。
    pub fn apply(self, mut quality: Quality) -> Quality {
        if self.0 >= 1 {
            quality.volumetric_fog = false;
            quality.motion_blur = false;
            quality.depth_of_field = false;
        }
        if self.0 >= 2 {
            quality.bloom = false;
            quality.shadow = quality.shadow.min(0.5);
        }
        if self.0 >= 3 {
            quality.shadow = 0.;
        }
        if self.0 >= 4 {
            quality.auto_exposure = false;
            quality.antialiasing = false;
            quality.culling_distance = quality.culling_distance.min(if self.0 >= 5 { 0.35 } else { 0.8 });
        }
        quality
    }
}

#[derive(Default)]
struct Meter {
    camera: Option<Entity>,
    cap: Option<f32>,
    occluded: bool,
    elapsed: f64,
    frames: u32,
    late: u32,
    slow: u8,
    fast: u8,
    steady: u8,
    hold: f64,
    before_reduction: Option<(f64, u8)>,
    // 按当前减负档记录恢复到相邻高画质档所需的帧率。更深一档的降级不应抹掉这次测量。
    restore_floor: [f64; 6],
}

impl Meter {
    fn reset_window(&mut self) {
        self.restore_floor.fill(0.);
        self.reset_samples();
    }

    fn reset_samples(&mut self) {
        self.elapsed = 0.;
        self.frames = 0;
        self.late = 0;
        self.slow = 0;
        self.fast = 0;
        self.steady = 0;
        self.before_reduction = None;
    }

    // 连续两个窗口不足 30 帧才减负，持续八个窗口有余量再恢复一档。
    // 切档后的管线创建时间不进入下一档统计，恢复失败时延长重试间隔。
    fn step(&mut self, dt: f64, level: EffectLevel, cap: Option<f32>) -> Option<(EffectLevel, f64)> {
        // 限帧更改前后的样本不能按同一目标统计。
        if self.cap != cap {
            self.reset_window();
            self.cap = cap;
            self.hold = 0.;
        }
        if dt <= 0. || !dt.is_finite() || dt > 1. {
            self.reset_window();
            return None;
        }
        // 忽略切档本身的耗时，再按完整窗口计数。
        if self.elapsed < 0. {
            self.elapsed = (self.elapsed + dt).min(0.);
            return None;
        }
        self.elapsed += dt;
        self.frames += 1;
        self.hold = (self.hold - dt).max(0.);
        let ceiling = cap.unwrap_or(f32::INFINITY) as f64;
        // 59.94 Hz 的隔帧呈现和毫秒计时量化都可能略低于名义的 30 Hz。
        // 只容纳每帧 0.1 ms 的时钟偏差，持续 29 FPS 仍正常减负。
        let smooth = 1. / (1. / 30. + 0.0001);
        let target = ceiling.min(smooth);
        if dt > 1.35 / target {
            self.late += 1;
        }
        // 连续慢帧尽快减负。单次加载尖峰不能缩短统计窗口。
        let severe = self.frames >= 4 && self.late * 4 >= self.frames * 3
            && (self.frames as f64) < self.elapsed * target * (2. / 3.);
        if self.elapsed < 0.75 && !(severe && self.elapsed >= 0.25) {
            return None;
        }
        let fps = self.frames as f64 / self.elapsed;
        let uneven = self.late >= 2 && self.late * 6 >= self.frames;
        self.frames = 0;
        self.late = 0;
        self.elapsed = 0.;
        // 连续重载时，刚减过一档且新档首个窗口仍严重超时，
        // 延续上一档已确认的低帧状态。只要出现一个平稳窗口就恢复正常判断。
        let still_overloaded = severe && matches!(self.before_reduction,
            Some((previous, 3)) if previous < target * (2. / 3.));
        let floor = &mut self.restore_floor[level.0 as usize];
        let normal = (ceiling * 0.985).clamp(target, 37.);
        // 用减负前后两档的实测比值估算恢复所需余量。场景变轻时仍能提前恢复。
        // 减负后仍不流畅时，不把后续的场景负载下降算作本档收益。
        if let Some((previous, remaining)) = self.before_reduction.take()
            && fps + 0.00001 >= target && !uneven
        {
            // 刷新率封顶时高帧率不代表还有余量。保留约一帧的估算误差，
            // 超过显示上限时由稳定窗口试升，不能把门槛截断到刷新率以内。
            *floor = floor.max((target + 1.) * fps / previous);
            // 首个窗口可能仍在编译管线。只取前三个窗口的最高帧率，之后场景变轻仍可恢复。
            if remaining > 1 {
                self.before_reduction = Some((previous, remaining - 1));
            }
        }
        let restore = normal.max(*floor);
        // 限帧或垂直同步可能掩盖余量。代价大的档位每分钟仍有一次稳定试升机会。
        let retry_windows = if *floor > normal { 80 } else { 32 };
        self.slow = if fps + 0.00001 < target || uneven { self.slow.saturating_add(1) } else { 0 };
        self.fast = if fps >= restore && !uneven && self.hold == 0. { self.fast.saturating_add(1) } else { 0 };
        // 垂直同步限制在 30 Hz 时永远达不到 37 FPS，长时间稳定才试升。
        self.steady = if self.hold == 0. && !uneven && fps + 0.00001 >= target {
            self.steady.saturating_add(1)
        } else { 0 };
        let next = if (self.slow >= 2 || still_overloaded) && level.0 < 5 {
            if self.hold > 0. {
                self.hold = 30.;
            }
            if NATIVE_POST_EFFECTS { level.0 + 1 } else { (level.0 + 1).max(2) }
        } else if (self.fast >= 8 || self.steady >= retry_windows) && level.0 > 0 {
            self.hold = 5.;
            if !NATIVE_POST_EFFECTS && level.0 == 2 { 0 } else { level.0 - 1 }
        } else {
            return None;
        };
        self.reset_samples();
        if next > level.0 {
            self.restore_floor[next as usize] = 0.;
            self.before_reduction = Some((fps, 3));
        }
        // 还有减负空间且严重低帧时才缩短空窗，末档和试升保留半秒稳定时间。
        self.elapsed = if next > level.0 && next < 5 && severe { -0.125 } else { -0.5 };
        Some((EffectLevel(next), fps))
    }
}

fn measure(
    time: Res<Time<Real>>,
    windows: Query<(Entity, &Window), With<PrimaryWindow>>,
    cameras: Query<(Entity, &Camera), With<MainCamera>>,
    mut occlusion: MessageReader<WindowOccluded>,
    quality: Res<Quality>,
    benchmark: Option<Res<crate::benchmark::Benchmark>>,
    pacing: Option<Res<bevy::winit::WinitSettings>>,
    mut level: ResMut<EffectLevel>,
    mut meter: Local<Meter>,
    start: Option<Res<Start>>,
) {
    if benchmark.is_some_and(|bench| bench.fixed_quality()) {
        meter.reset_window();
        level.set_if_neq(EffectLevel::default());
        return;
    }
    let Ok((id, window)) = windows.single() else {
        meter.reset_window();
        return;
    };
    for event in occlusion.read().filter(|event| event.window == id) {
        meter.occluded = event.occluded;
    }
    let view = cameras.single().ok();
    let camera = view.map(|(id, _)| id);
    if meter.camera != camera {
        meter.camera = camera;
        meter.reset_window();
        meter.hold = 0.;
        level.set_if_neq(start.as_deref().copied().unwrap_or_default().0);
    }
    // 失焦但保持连续渲染的可见窗口仍按实际帧时调整。后台节能等待不能算作 GPU 负载。
    let continuous = pacing.is_some_and(|p| matches!(p.unfocused_mode, bevy::winit::UpdateMode::Continuous));
    if !view.is_some_and(|(_, camera)| camera.is_active) || (!window.focused && !continuous) || !window.visible || meter.occluded {
        meter.reset_window();
        return;
    }
    if let Some((next, fps)) = meter.step(time.delta_secs_f64(), *level, quality.max_fps) {
        info!("自动画质 {:.1} FPS，效果减负档 {} → {}", fps, level.0, next.0);
        *level = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(meter: &mut Meter, level: &mut EffectLevel, frames: usize, fps: f64, cap: Option<f32>) {
        for _ in 0..frames {
            if let Some((next, _)) = meter.step(1. / fps, *level, cap) {
                *level = next;
            }
        }
    }

    #[test]
    fn smooth_at_thirty_and_frequent_long_frames_are_distinct() {
        let (mut meter, mut level) = (Meter::default(), EffectLevel::default());
        for fps in [29.97, 30., 31., 42., 59.94] {
            run(&mut meter, &mut level, 400, fps, None);
            assert_eq!(level.0, 0);
        }
        for _ in 0..40 {
            run(&mut meter, &mut level, 1, 20., None);
            run(&mut meter, &mut level, 2, 100., None);
        }
        assert_ne!(level.0, 0);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn hardware_start_is_not_a_permanent_ceiling() {
        use wgpu_types::DeviceType::*;
        for (kind, storage, expected) in [(DiscreteGpu, 8, 0), (IntegratedGpu, 8, 1), (DiscreteGpu, 4, 2), (VirtualGpu, 8, 3), (Cpu, 8, 5)] {
            let mut level = EffectLevel::initial(kind, storage);
            assert_eq!(level.0, expected);
            run(&mut Meter::default(), &mut level, 4800, 60., None);
            assert_eq!(level.0, 0);
            assert_eq!(level.ambient_occlusion(storage), NATIVE_POST_EFFECTS && storage >= 5);
        }
    }

    #[test]
    fn ignores_single_stalls_and_user_caps() {
        let (mut meter, mut level) = (Meter::default(), EffectLevel::default());
        run(&mut meter, &mut level, 400, 20., Some(20.));
        assert_eq!(level.0, 0);
        run(&mut meter, &mut level, 300, 30., None);
        run(&mut meter, &mut level, 20, 20., None);
        run(&mut meter, &mut level, 90, 60., None);
        run(&mut meter, &mut level, 1, 5., None);
        run(&mut meter, &mut level, 90, 60., None);
        assert_eq!(level.0, 0);
    }

    #[test]
    fn thirty_hz_can_recover_without_bouncing() {
        let (mut meter, mut level) = (Meter::default(), EffectLevel(2));
        run(&mut meter, &mut level, 600, 30., None);
        assert_eq!(level.0, 2);
        run(&mut meter, &mut level, 180, 30., None);
        assert!(level.0 < 2);
        run(&mut meter, &mut level, 36, 20., None);
        assert_eq!(level.0, 2);
        run(&mut meter, &mut level, 750, 30., None);
        assert_eq!(level.0, 2);
    }

    #[test]
    fn sustained_overload_rechecks_each_reduction_without_waiting_half_a_second() {
        let (mut meter, mut level) = (Meter::default(), EffectLevel::default());
        run(&mut meter, &mut level, 5, 18., None);
        assert_eq!(level.0, 0);
        run(&mut meter, &mut level, 5, 18., None);
        assert_eq!(level.0, if NATIVE_POST_EFFECTS { 1 } else { 2 });
        for _ in level.0..5 {
            let before = level.0;
            run(&mut meter, &mut level, 8, 18., None);
            assert_eq!(level.0, before + 1);
        }
        run(&mut meter, &mut level, 120, 34., None);
        assert_eq!(level.0, 5);
    }

    #[test]
    fn a_recovered_view_or_a_single_stall_stops_fast_reductions() {
        let (mut meter, mut level) = (Meter::default(), EffectLevel(2));
        run(&mut meter, &mut level, 10, 18., None);
        assert_eq!(level.0, 3);
        run(&mut meter, &mut level, 12, 30., None);
        run(&mut meter, &mut level, 1, 2., None);
        run(&mut meter, &mut level, 60, 30., None);
        assert_eq!(level.0, 3);
        run(&mut meter, &mut level, 5, 18., None);
        assert_eq!(level.0, 3);
        run(&mut meter, &mut level, 60, 30., None);
        assert_eq!(level.0, 3);
    }

    #[test]
    fn a_thirty_frame_cap_still_reacts_to_sustained_twenty_nine() {
        let (mut meter, mut level) = (Meter::default(), EffectLevel::default());
        run(&mut meter, &mut level, 400, 29.97, Some(30.));
        assert_eq!(level.0, 0);
        run(&mut meter, &mut level, 80, 29., Some(30.));
        assert!(level.0 > 0);
    }

    #[test]
    fn changing_caps_discards_partial_windows() {
        let mut meter = Meter::default();
        let mut level = EffectLevel::default();
        for _ in 0..4 {
            run(&mut meter, &mut level, 12, 20., Some(20.));
            run(&mut meter, &mut level, 6, 60., None);
        }
        for _ in 0..180 {
            assert!(meter.step(0.033333334, level, None).is_none());
        }
        assert_eq!(level.0, 0);
    }

    #[test]
    fn needs_headroom_and_retries_failed_restoration_later() {
        let (mut meter, mut level) = (Meter::default(), EffectLevel::default());
        run(&mut meter, &mut level, 32, 20., None);
        assert_eq!(level.0, if NATIVE_POST_EFFECTS { 1 } else { 2 });
        run(&mut meter, &mut level, 360, 34., None);
        assert_ne!(level.0, 0);
        run(&mut meter, &mut level, 480, 60., None);
        assert_eq!(level.0, 0);
        run(&mut meter, &mut level, 60, 20., None);
        assert_ne!(level.0, 0);
        run(&mut meter, &mut level, 600, 60., None);
        assert_ne!(level.0, 0);
        run(&mut meter, &mut level, 3600, 60., None);
        assert_eq!(level.0, 0);
    }

    #[test]
    fn expensive_effects_wait_for_a_lighter_scene() {
        let (mut meter, mut level) = (Meter::default(), EffectLevel(4));
        run(&mut meter, &mut level, 10, 19., None);
        assert_eq!(level.0, 5);
        run(&mut meter, &mut level, 1400, 38.4, None);
        assert_eq!(level.0, 5);
        run(&mut meter, &mut level, 500, 60., None);
        assert_eq!(level.0, 5);
        run(&mut meter, &mut level, 560, 72., None);
        assert_eq!(level.0, 4);
    }

    #[test]
    fn a_sixty_hz_ceiling_does_not_trigger_repeated_expensive_probes() {
        for previous in [28.6, 29.5] {
            let (mut meter, mut level) = (Meter::default(), EffectLevel(4));
            run(&mut meter, &mut level, 46, previous, None);
            assert_eq!(level.0, 5);
            run(&mut meter, &mut level, 2100, 59.94, None);
            assert_eq!(level.0, 5);
            run(&mut meter, &mut level, 1700, 59.94, None);
            assert_eq!(level.0, 4);
        }
    }

    #[test]
    fn a_deeper_reduction_preserves_the_cost_of_an_expensive_pass() {
        let (mut meter, mut level) = (Meter::default(), EffectLevel(3));
        run(&mut meter, &mut level, 40, 24., None);
        run(&mut meter, &mut level, 220, 58., None);
        assert_eq!(level.0, 4);
        run(&mut meter, &mut level, 72, 28., None);
        assert_eq!(level.0, 5);
        run(&mut meter, &mut level, 110, 34., None);
        run(&mut meter, &mut level, 1500, 60., None);
        assert_eq!(level.0, 4);
        // 更换视图以后不再沿用上个视图的代价。
        meter.reset_window();
        run(&mut meter, &mut level, 410, 60., None);
        assert_eq!(level.0, 3);
    }

    #[test]
    fn a_slow_first_window_cannot_hide_the_cost_of_restoring() {
        let (mut meter, mut level) = (Meter::default(), EffectLevel(4));
        run(&mut meter, &mut level, 44, 28.6, None);
        run(&mut meter, &mut level, 68, 53., None);
        run(&mut meter, &mut level, 1100, 59.94, None);
        assert_eq!(level.0, 5);
    }

    #[test]
    fn measured_cost_does_not_block_capped_recovery_forever() {
        let (mut meter, mut level) = (Meter::default(), EffectLevel(4));
        run(&mut meter, &mut level, 10, 19., Some(30.));
        run(&mut meter, &mut level, 1200, 30., Some(30.));
        assert_eq!(level.0, 5);
        run(&mut meter, &mut level, 720, 30., Some(30.));
        assert_eq!(level.0, 4);
    }

    #[test]
    fn a_lower_user_cap_can_also_retry_an_expensive_effect() {
        let (mut meter, mut level) = (Meter::default(), EffectLevel(4));
        run(&mut meter, &mut level, 14, 12., Some(20.));
        assert_eq!(level.0, 5);
        run(&mut meter, &mut level, 1300, 20., Some(20.));
        assert_eq!(level.0, 4);
    }

    #[test]
    fn levels_preserve_user_controls_and_recover_in_order() {
        let request = Quality { bloom: false, motion_blur: false, shadow: 0.1, ..default() };
        let (mut meter, mut level) = (Meter::default(), EffectLevel::default());
        run(&mut meter, &mut level, 240, 20., None);
        assert_eq!(level.0, 5);
        for _ in 0..5000 {
            let active = level.apply(request);
            assert!(!active.bloom && !active.motion_blur);
            assert!(active.shadow <= request.shadow);
            assert_eq!(active.texture_quality, request.texture_quality);
            assert!(active.culling_distance <= request.culling_distance);
            assert_eq!(active.ground_detail, request.ground_detail);
            let old = level.0;
            run(&mut meter, &mut level, 1, 60., None);
            assert!(old == level.0 || old == level.0 + 1 || (!NATIVE_POST_EFFECTS && old == 2 && level.0 == 0));
        }
        assert_eq!(level.apply(request), request);
    }

    #[test]
    fn standalone_shadows_follow_changes_and_new_suns() {
        let mut app = App::new();
        app.init_resource::<Quality>().init_resource::<bevy::light::DirectionalLightShadowMap>()
            .add_systems(PostUpdate, shadows);
        let spawn = |app: &mut App| app.world_mut().spawn((DirectionalLight::default(), AdaptiveShadows { contact: false })).id();
        let a = spawn(&mut app);
        for i in [0, 2, 3, 5, 3, 2, 0] {
            app.insert_resource(EffectLevel(i));
            app.update();
            let light = app.world().get::<DirectionalLight>(a).unwrap();
            assert_eq!(light.shadow_maps_enabled, i < 5);
            assert!(!light.contact_shadows_enabled);
            assert_eq!(app.world().resource::<bevy::light::DirectionalLightShadowMap>().size, EffectLevel(i).shadow_size(1.));
        }
        let b = spawn(&mut app);
        app.update();
        assert!(app.world().get::<DirectionalLight>(b).unwrap().shadow_maps_enabled);
    }

    #[test]
    fn reflections_and_unsupported_passes_follow_the_same_level() {
        let screen = UVec2::new(1200, 720);
        for (i, width) in [1200, 1200, 900, 800, 1200, 1200].into_iter().enumerate() {
            let level = EffectLevel(i as u8);
            assert_eq!(level.reflection_size(screen).x, width);
            assert_eq!(level.reflection_enabled(), i < 4);
            assert_eq!(level.dynamic_shadows(), i < 5);
            assert_eq!(level.contact_shadows(), i < 3);
            assert!(!level.ambient_occlusion(4));
        }
    }

    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    #[test]
    fn desktop_background_ticks_leave_quality_and_foreground_intact() {
        use bevy::winit::{UpdateMode, WinitSettings};
        use std::time::Duration;
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<WinitSettings>()
            .add_message::<WindowOccluded>()
            .add_plugins(AdaptivePlugin);
        let id = app.world_mut().spawn((PrimaryWindow, Window { focused: false, ..default() })).id();
        app.world_mut().spawn((MainCamera, Camera::default()));
        for _ in 0..40 {
            app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(100));
            app.update();
        }
        let pacing = app.world().resource::<WinitSettings>();
        assert_eq!(pacing.update_mode(false), UpdateMode::reactive_low_power(Duration::from_millis(100)));
        assert_eq!(pacing.update_mode(true), UpdateMode::Continuous);
        assert_eq!(app.world().resource::<EffectLevel>().0, 0);
        app.world_mut().get_mut::<Window>(id).unwrap().focused = true;
        for _ in 0..40 {
            app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(100));
            app.update();
        }
        assert!(app.world().resource::<EffectLevel>().0 > 0);
    }

    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    #[test]
    fn custom_background_mode_is_preserved() {
        use bevy::winit::WinitSettings;
        for settings in [WinitSettings::continuous(), WinitSettings::desktop_app()] {
            let expected = settings.unfocused_mode;
            let mut app = App::new();
            app.insert_resource(settings).add_systems(PreStartup, background_pacing);
            app.update();
            assert_eq!(app.world().resource::<WinitSettings>().unfocused_mode, expected);
        }
    }

    #[test]
    fn view_tracks_new_grass_and_replaced_cameras_without_post_effects() {
        use super::super::{Grass, sync_view};
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .add_message::<WindowOccluded>()
            .add_plugins(AdaptivePlugin)
            .insert_resource(Quality { ground_detail: false, culling_distance: 0.6, ..default() })
            .insert_resource(EffectLevel(5))
            .add_systems(Update, sync_view);
        let camera = app.world_mut().spawn((MainCamera, Projection::default())).id();
        let far = |app: &App, id| {
            let Projection::Perspective(p) = app.world().get::<Projection>(id).unwrap() else { panic!() };
            p.far
        };
        app.update();
        assert_eq!(far(&app, camera), 157.);
        let grass = app.world_mut().spawn((Visibility::Inherited, MeshMaterial3d::<Grass>::default())).id();
        app.update();
        assert_eq!(app.world().get::<Visibility>(grass), Some(&Visibility::Hidden));
        app.insert_resource(EffectLevel(0));
        app.update();
        assert_eq!(far(&app, camera), 212.);
        app.world_mut().despawn(camera);
        let next = app.world_mut().spawn((MainCamera, Projection::default())).id();
        app.update();
        assert_eq!(far(&app, next), 212.);
        app.world_mut().resource_mut::<Quality>().ground_detail = true;
        app.update();
        assert_eq!(app.world().get::<Visibility>(grass), Some(&Visibility::Inherited));
    }

    #[test]
    fn sync_installs_and_restores_only_requested_effects() {
        use super::super::{FogSun, Lighting, sync};
        use bevy::{
            light::VolumetricLight,
            pbr::ScreenSpaceAmbientOcclusion,
            post_process::{bloom::Bloom, motion_blur::MotionBlur},
        };
        let mut app = App::new();
        app.init_resource::<bevy::light::DirectionalLightShadowMap>()
            .init_resource::<Quality>()
            .init_resource::<EffectLevel>()
            .insert_resource(Lighting { threshold: 0.6, bright_offset: 0.5, light_isolation: 5.6, blue_shift: 0.52, middle_grey: 0.235, expose: 5.25, min_lum: 0.26, max_lum: 1. })
            .add_systems(Update, sync);
        app.world_mut().spawn(Window::default());
        let sun = app.world_mut().spawn_empty().id();
        let camera = app.world_mut().spawn((MainCamera, Projection::default())).id();
        if NATIVE_POST_EFFECTS {
            app.world_mut().entity_mut(camera).insert(FogSun(sun));
        }
        for load in [0, 1, 2, 3, 4, 5, 4, 3, 2, 1, 0] {
            if load == 3 {
                app.world_mut().resource_mut::<Quality>().motion_blur = false;
            }
            app.insert_resource(EffectLevel(load));
            app.update();
            let view = app.world().entity(camera);
            assert_eq!(view.contains::<Bloom>(), load < 2);
            assert_eq!(view.contains::<bevy::anti_alias::fxaa::Fxaa>(), crate::WEBGL2 && load < 4);
            assert_eq!(view.contains::<bevy::anti_alias::taa::TemporalAntiAliasing>(), !crate::WEBGL2 && load < 4);
            assert_eq!(app.world().entity(sun).contains::<VolumetricLight>(), NATIVE_POST_EFFECTS && load == 0);
            assert!(!view.contains::<ScreenSpaceAmbientOcclusion>(), "无渲染设备不能启用环境遮蔽");
            assert_eq!(EffectLevel(load).ambient_occlusion(5), NATIVE_POST_EFFECTS && load < 4);
            assert_eq!(view.contains::<MotionBlur>(), NATIVE_POST_EFFECTS && load == 0 && app.world().resource::<Quality>().motion_blur);
            assert_eq!(app.world().resource::<bevy::light::DirectionalLightShadowMap>().size, [2048, 2048, 1024, 512, 512, 512][load as usize]);
        }
        app.world_mut().resource_mut::<Quality>().antialiasing = false;
        app.update();
        let view = app.world().entity(camera);
        assert!(!view.contains::<bevy::anti_alias::fxaa::Fxaa>());
        assert!(!view.contains::<bevy::anti_alias::taa::TemporalAntiAliasing>());
    }
}
