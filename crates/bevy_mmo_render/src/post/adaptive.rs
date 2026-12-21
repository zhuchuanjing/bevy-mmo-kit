//! 只按主视图实际帧时调整临时效果，不改写游戏保存的画质。
use super::{MainCamera, NATIVE_POST_EFFECTS, Quality};
use bevy::{
    prelude::*,
    window::{PrimaryWindow, WindowOccluded},
};

#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectLevel(u8);

impl EffectLevel {
    pub(super) fn reduced(self) -> bool {
        self.0 != 0
    }

    pub(super) fn apply(self, mut quality: Quality) -> Quality {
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
        quality
    }
}

#[derive(Default)]
pub(super) struct Meter {
    camera: Option<Entity>,
    cap: Option<f32>,
    occluded: bool,
    elapsed: f64,
    frames: u32,
    slow: u8,
    fast: u8,
    hold: f64,
}

impl Meter {
    fn reset_window(&mut self) {
        self.elapsed = 0.;
        self.frames = 0;
        self.slow = 0;
        self.fast = 0;
    }

    // 连续两个窗口不足 30 帧才减负，持续八个窗口有余量再恢复一档。
    // 切档后的管线创建时间不进入下一档统计，恢复失败时延长重试间隔。
    fn step(&mut self, dt: f64, level: EffectLevel, cap: Option<f32>) -> Option<(EffectLevel, f64)> {
        // 限帧更改前后的样本不能按同一目标统计。
        if self.cap != cap {
            self.reset_window();
            self.cap = cap;
        }
        if dt <= 0. || !dt.is_finite() || dt > 1. {
            self.reset_window();
            return None;
        }
        // 切档时等待半秒，再用完整窗口开始计数。
        if self.elapsed < 0. {
            self.elapsed = (self.elapsed + dt).min(0.);
            return None;
        }
        self.elapsed += dt;
        self.frames += 1;
        self.hold = (self.hold - dt).max(0.);
        if self.elapsed < 0.75 {
            return None;
        }
        let fps = self.frames as f64 / self.elapsed;
        self.frames = 0;
        self.elapsed = 0.;
        let ceiling = cap.unwrap_or(f32::INFINITY) as f64;
        let target = if ceiling <= 30. { ceiling * 0.95 } else { 30. };
        let restore = (ceiling * 0.985).min(37.);
        self.slow = if fps + 0.00001 < target { self.slow.saturating_add(1) } else { 0 };
        self.fast = if fps >= restore && self.hold == 0. { self.fast.saturating_add(1) } else { 0 };
        let next = if self.slow >= 2 && level.0 < 3 {
            if self.hold > 0. {
                self.hold = 30.;
            }
            if NATIVE_POST_EFFECTS { level.0 + 1 } else { (level.0 + 1).max(2) }
        } else if self.fast >= 8 && level.0 > 0 {
            self.hold = 5.;
            if !NATIVE_POST_EFFECTS && level.0 == 2 { 0 } else { level.0 - 1 }
        } else {
            return None;
        };
        self.reset_window();
        self.elapsed = -0.5;
        Some((EffectLevel(next), fps))
    }
}

pub(super) fn measure(
    time: Res<Time<Real>>,
    windows: Query<(Entity, &Window), With<PrimaryWindow>>,
    cameras: Query<(Entity, &Camera), With<MainCamera>>,
    mut occlusion: MessageReader<WindowOccluded>,
    quality: Res<Quality>,
    benchmark: Option<Res<crate::benchmark::Benchmark>>,
    pacing: Option<Res<bevy::winit::WinitSettings>>,
    mut level: ResMut<EffectLevel>,
    mut meter: Local<Meter>,
) {
    if benchmark.is_some_and(|bench| bench.fixed_quality()) {
        level.set_if_neq(EffectLevel::default());
        return;
    }
    let Ok((id, window)) = windows.single() else { return };
    for event in occlusion.read().filter(|event| event.window == id) {
        meter.occluded = event.occluded;
    }
    let camera = cameras.single().ok().filter(|(_, cam)| cam.is_active).map(|(id, _)| id);
    if meter.camera != camera {
        meter.camera = camera;
        meter.reset_window();
        meter.hold = 0.;
        level.set_if_neq(EffectLevel::default());
    }
    // 失焦但保持连续渲染的可见窗口仍按实际帧时调整。后台节能等待不能算作 GPU 负载。
    let continuous = pacing.is_some_and(|p| matches!(p.unfocused_mode, bevy::winit::UpdateMode::Continuous));
    if camera.is_none() || (!window.focused && !continuous) || !window.visible || meter.occluded {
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
    fn levels_preserve_user_controls_and_recover_in_order() {
        let request = Quality { bloom: false, motion_blur: false, shadow: 0.1, ..default() };
        let (mut meter, mut level) = (Meter::default(), EffectLevel::default());
        run(&mut meter, &mut level, 240, 20., None);
        assert_eq!(level.0, 3);
        for _ in 0..5000 {
            let active = level.apply(request);
            assert!(!active.bloom && !active.motion_blur);
            assert!(active.shadow <= request.shadow);
            assert_eq!(active.texture_quality, request.texture_quality);
            assert_eq!(active.culling_distance, request.culling_distance);
            assert_eq!(active.ground_detail, request.ground_detail);
            let old = level.0;
            run(&mut meter, &mut level, 1, 60., None);
            assert!(old == level.0 || old == level.0 + 1 || (!NATIVE_POST_EFFECTS && old == 2 && level.0 == 0));
        }
        assert_eq!(level.apply(request), request);
    }

    #[test]
    fn sync_installs_and_restores_only_requested_effects() {
        use super::super::{FogSun, Lighting, ScreenSpaceAmbientOcclusionQualityLevel, sync};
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
        for load in [0, 1, 2, 3, 2, 1, 0] {
            if load == 3 {
                app.world_mut().resource_mut::<Quality>().motion_blur = false;
            }
            app.insert_resource(EffectLevel(load));
            app.update();
            let view = app.world().entity(camera);
            assert_eq!(view.contains::<Bloom>(), load < 2);
            assert_eq!(app.world().entity(sun).contains::<VolumetricLight>(), NATIVE_POST_EFFECTS && load == 0);
            assert_eq!(view.contains::<ScreenSpaceAmbientOcclusion>(), NATIVE_POST_EFFECTS);
            if let Some(ao) = view.get::<ScreenSpaceAmbientOcclusion>() {
                assert_eq!(ao.quality_level == ScreenSpaceAmbientOcclusionQualityLevel::Low, load > 0);
            }
            assert_eq!(view.contains::<MotionBlur>(), NATIVE_POST_EFFECTS && load == 0 && app.world().resource::<Quality>().motion_blur);
            assert_eq!(app.world().resource::<bevy::light::DirectionalLightShadowMap>().size, [2048, 2048, 1024, 512][load as usize]);
        }
    }
}
