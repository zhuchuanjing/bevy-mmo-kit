//! 轨道镜头：输入换算、转向平滑、遮挡探针与本机角色剔除。
//!
//! 界面闸门、镜头速度设置、自动跟随开关和遮挡探针由游戏侧给出，镜头本身的插值和装位在这里。
use bevy::{
    camera::visibility::VisibleEntities,
    input::mouse::MouseScrollUnit,
    prelude::*,
};

/// 轨道镜头的当前角度与距离。
#[derive(Resource, PartialEq, Clone, Copy, Debug)]
pub struct Orbit {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl Default for Orbit {
    fn default() -> Self {
        Self { yaw: 0.79, pitch: 0.22, distance: 5.6 }
    }
}

/// 键盘转向的角度。空中时转速加倍。
pub fn turn_angle(keys: &ButtonInput<KeyCode>, airborne: bool, dt: f32) -> f32 {
    use KeyCode::*;
    let turn = keys.pressed(KeyQ) as i8 + keys.pressed(ArrowLeft) as i8 - keys.pressed(KeyE) as i8 - keys.pressed(ArrowRight) as i8;
    turn.signum() as f32 * std::f32::consts::PI * if airborne { 2. * dt } else { dt }
}

/// 轨道镜头的手感参数，由游戏侧按各自原版给出。
#[derive(Clone, Copy)]
pub struct OrbitTuning {
    /// 是否接受键盘转向（Q/E 与方向键，空中转速加倍）。
    pub keyboard: bool,
    /// 拖动时每像素的偏航弧度，向右拖为正。
    pub yaw: f32,
    /// 拖动时每像素的俯仰弧度，向下拖为正；为零时俯仰不由拖动决定。
    pub pitch: f32,
    /// 滚轮每格推进的距离（米）。
    pub zoom: f32,
    /// 滚轮推进时帧间隔的封顶值（秒），不封顶时给无穷大。
    pub zoom_dt_cap: f32,
    /// 距离范围（米）。
    pub distance: (f32, f32),
    /// 俯仰范围（弧度），`pitch` 为零时不使用。
    pub pitch_range: (f32, f32),
}

/// 一帧镜头输入。界面是否放行、面板是否打开、能否自由拖动由游戏侧判断。
#[derive(Clone, Copy)]
pub struct OrbitInput {
    /// 界面允许移动与转向。
    pub controls: bool,
    /// 有面板打开，此时只接受键盘转向。
    pub panel_open: bool,
    /// 鼠标可以拖动和滚轮缩放。
    pub free_camera: bool,
    /// 鼠标左键或右键按下。
    pub drag: bool,
    pub airborne: bool,
    pub motion: Vec2,
    pub scroll: Option<MouseScroll>,
    pub dt: f32,
}

/// 鼠标滚轮一帧的累计量。
#[derive(Clone, Copy)]
pub struct MouseScroll {
    pub delta: f32,
    pub unit: MouseScrollUnit,
}

/// 按输入更新轨道镜头。
pub fn orbit(cam: &mut Orbit, input: OrbitInput, keys: &ButtonInput<KeyCode>, tuning: &OrbitTuning) {
    if !input.controls {
        return;
    }
    if tuning.keyboard {
        cam.yaw += turn_angle(keys, input.airborne, input.dt);
    }
    if input.panel_open {
        return;
    }
    if input.free_camera && input.drag {
        cam.yaw -= input.motion.x * tuning.yaw;
        if tuning.pitch != 0. {
            cam.pitch = (cam.pitch + input.motion.y * tuning.pitch).clamp(tuning.pitch_range.0, tuning.pitch_range.1);
        }
    }
    if input.free_camera && let Some(scroll) = input.scroll.filter(|scroll| scroll.delta != 0.) {
        let steps = match scroll.unit {
            MouseScrollUnit::Line => scroll.delta,
            MouseScrollUnit::Pixel => scroll.delta / 100.,
        };
        cam.distance = (cam.distance - steps * tuning.zoom * input.dt.min(tuning.zoom_dt_cap)).clamp(tuning.distance.0, tuning.distance.1);
    }
}

/// 从当前轨道绕角色一圈。正面推近，同时抬高注视点，结束时恢复原距离、俯仰与高度。
/// 返回临时轨道，不修改玩家选择的跟随参数。遮挡仍由调用方的场景探针处理。
pub fn portrait(base: Orbit, height: f32, progress: f32) -> (Orbit, f32) {
    let u = progress.clamp(0., 1.);
    if u == 0. || u == 1. { return (base, height); }
    let angle = std::f32::consts::TAU * u * u * (3. - 2. * u);
    let close = (0.5 - 0.5 * angle.cos()).powi(2);
    let lens = Orbit {
        yaw: base.yaw + angle,
        pitch: base.pitch.lerp(0.055, close),
        distance: base.distance.lerp(1.36, close),
    };
    (lens, height.lerp(1.38, close))
}

#[test]
fn portrait_returns_to_the_chosen_orbit() {
    let base = Orbit { yaw: 1.13, pitch: 0.46, distance: 9. };
    for t in [-1., 0., 1., 2.] {
        assert_eq!(portrait(base, 1.6, t), (base, 1.6));
    }
    let (lens, height) = portrait(base, 1.6, 0.5);
    assert!((lens.distance - 1.36).abs() < 1e-5 && (height - 1.38).abs() < 1e-5);
    assert!((lens.yaw - base.yaw - std::f32::consts::PI).abs() < 1e-5);
}

/// 镜头相对注视点的偏移：偏航绕 Y 轴，俯仰向下为正。
pub fn offset(yaw: f32, pitch: f32, distance: f32) -> Vec3 {
    Quat::from_euler(EulerRot::YXZ, yaw, -pitch, 0.) * Vec3::Z * distance
}

/// 按注视点与轨道参数摆放相机。不需要遮挡探针与平滑的游戏直接用它。
pub fn place(center: Vec3, cam: &Orbit) -> Transform {
    Transform::from_translation(center + offset(cam.yaw, cam.pitch, cam.distance)).looking_at(center, Vec3::Y)
}

/// 镜头跟随的持续状态。
#[derive(Default)]
pub struct Follow {
    target: Option<(Vec2, f32)>,
    yaw: Option<f32>,
    smooth: f32,
    settled: Option<(Vec3, f32, f32, f32)>,
}

impl Follow {
    // XYPlayerCamera.CalcCurrentYaw 的速度由角度差（度）决定，插值沿较短弧。
    fn turn(&mut self, expected: f32, drag: bool, dt: f32) -> f32 {
        let current = self.yaw.unwrap_or(expected);
        let delta = (expected - current).to_degrees();
        let angle = delta.abs() % 360.;
        let speed = (360. / angle.powi(2)).max(10.);
        let fraction = (dt * speed).min(1.);
        let next = if drag || angle == 0. || fraction >= 1. {
            expected
        } else {
            let shortest = (delta + 180.).rem_euclid(360.) - 180.;
            current + (if shortest == -180. { 180. } else { shortest } * fraction).to_radians()
        };
        self.yaw = Some(next);
        next
    }

    fn position(&mut self, from: Vec3, to: Vec3, hit: bool, dt: f32) -> Vec3 {
        if from.distance_squared(to) >= 144. || from.abs_diff_eq(to, 0.00001) {
            return to;
        }
        if hit {
            self.smooth = dt * 5.;
        } else if self.smooth < 1. {
            self.smooth += dt * 5.;
        }
        let next = from.lerp(to, self.smooth.min(1.));
        if next == from && dt > 0. { to } else { next }
    }
}

/// 一帧跟随所需的输入。
pub struct FollowInput {
    /// 注视点。
    pub center: Vec3,
    /// 角色朝向（弧度）。
    pub facing: f32,
    /// 角色开始移动时镜头自动转到身后。
    pub auto_behind: bool,
    /// 正在拖动镜头。
    pub drag: bool,
    /// 录制或基准模式，镜头不受角色影响。
    pub scripted: bool,
    /// 角色正沿对话或寻路路线移动。
    pub moving: bool,
    /// 遮挡探针或地图自上次同步后有变化。
    pub world_changed: bool,
    pub dt: f32,
}

/// 按注视点、轨道参数和遮挡探针算出主相机位置。画面未变时返回 `None`，
/// 游戏侧用 `set_if_neq` 写入，避免无变化时触发变更检测。
pub fn follow(
    state: &mut Follow,
    cam: &mut Orbit,
    camera: &Transform,
    input: FollowInput,
    probe: impl FnOnce(Vec3, Vec3) -> Option<Vec3>,
) -> Option<Transform> {
    let dt = input.dt.min(1. / 30.);
    let target = (input.center.xz(), input.facing);
    let changed = state.target.replace(target) != Some(target);
    if changed && !input.scripted && !input.drag && input.auto_behind && !input.moving {
        cam.yaw = input.facing;
    }
    let yaw = state.turn(cam.yaw, input.drag || input.scripted, dt);
    let view = (input.center, yaw, cam.pitch, cam.distance);
    if state.settled == Some(view) && !input.world_changed {
        return None;
    }
    let eye = input.center + offset(yaw, cam.pitch, cam.distance);
    let hit = probe(input.center, eye);
    let end = hit.unwrap_or(eye);
    let next = state.position(camera.translation, end, hit.is_some(), dt);
    state.settled = (next == end).then_some(view);
    Some(Transform::from_translation(next).looking_at(input.center, Vec3::Y))
}

// 柱子可能将观察点推到近裁面内。只从本帧主相机剔除本人的网格，保留原相机轨迹、投影和水面反射。
pub fn clip_local_avatar(
    avatar: Entity,
    avatar_pose: &GlobalTransform,
    target_height: f32,
    eye: &GlobalTransform,
    projection: &Projection,
    visible: &mut VisibleEntities,
    parents: &Query<&ChildOf>,
) {
    let Projection::Perspective(lens) = projection else { return };
    let target = avatar_pose.translation() + Vec3::Y * target_height;
    if (target - eye.translation()).dot(*eye.forward()) > lens.near {
        return;
    }
    visible.get_mut(std::any::TypeId::of::<Mesh3d>()).retain(|&mesh| !parents.iter_ancestors(mesh).any(|entity| entity == avatar));
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::input::keyboard::KeyCode::*;

    fn keys(pressed: &[KeyCode]) -> ButtonInput<KeyCode> {
        let mut input = ButtonInput::default();
        for key in pressed {
            input.press(*key);
        }
        input
    }

    #[test]
    fn keyboard_turn_follows_keys_and_doubles_in_the_air() {
        // Q 与左方向键左转，E 与右方向键右转，空中转速加倍。
        assert_eq!(turn_angle(&keys(&[KeyQ]), false, 0.5), std::f32::consts::PI * 0.5);
        assert_eq!(turn_angle(&keys(&[KeyE]), true, 0.25), -std::f32::consts::PI * 0.5);
        assert_eq!(turn_angle(&keys(&[ArrowLeft]), false, 0.5), std::f32::consts::PI * 0.5);
        assert_eq!(turn_angle(&keys(&[KeyE, ArrowLeft]), false, 0.5), 0.);
    }

    // 启用键盘转向，拖动灵敏度按输入速度换算，滚轮每格 30 米每秒。
    pub(super) fn keyboard_tuning(speed: f32) -> OrbitTuning {
        let drag = 0.005 * (speed + 60.) / 260.;
        OrbitTuning { keyboard: true, yaw: drag, pitch: drag, zoom: 30., zoom_dt_cap: 1. / 30., distance: (1.2, 15.), pitch_range: (-45f32.to_radians(), 80f32.to_radians()) }
    }

    #[test]
    fn orbit_respects_gates_and_clamps_pitch_and_distance() {
        let start = Orbit { yaw: 1., pitch: 0.2, distance: 8. };
        let mut cam = start;
        // 界面不放行时任何输入都不生效。
        orbit(&mut cam, OrbitInput { controls: false, panel_open: false, free_camera: true, drag: true, airborne: false, motion: Vec2::new(40., 40.), scroll: Some(MouseScroll { delta: 1., unit: MouseScrollUnit::Line }), dt: 0.1 }, &keys(&[KeyQ]), &keyboard_tuning(60.));
        assert_eq!(cam, start);
        // 面板打开时只接受键盘转向。
        orbit(&mut cam, OrbitInput { controls: true, panel_open: true, free_camera: true, drag: true, airborne: false, motion: Vec2::new(40., 40.), scroll: None, dt: 0.1 }, &keys(&[KeyQ]), &keyboard_tuning(60.));
        assert!((cam.yaw - (1. + std::f32::consts::PI * 0.1)).abs() < 1e-6);
        assert_eq!((cam.pitch, cam.distance), (0.2, 8.));
        // 自由拖动与滚轮缩放，按原版速度换算并夹在范围内。
        let mut cam = Orbit { yaw: 0., pitch: 1.5, distance: 14.9 };
        let drag = OrbitInput { controls: true, panel_open: false, free_camera: true, drag: true, airborne: false, motion: Vec2::new(10., 500.), scroll: Some(MouseScroll { delta: -100., unit: MouseScrollUnit::Pixel }), dt: 1. };
        orbit(&mut cam, drag, &keys(&[]), &keyboard_tuning(260.));
        assert!((cam.yaw + 10. * 0.005 * 320. / 260.).abs() < 1e-6);
        assert_eq!(cam.pitch, 80f32.to_radians());
        // 一行滚轮按 30 米每秒推进，帧间隔封顶 1/30 秒，所以这一帧拉远 1 米并夹在 15。
        assert_eq!(cam.distance, 15.);
        let mut cam = Orbit { yaw: 0., pitch: 0., distance: 1.5 };
        let drag = OrbitInput { scroll: Some(MouseScroll { delta: 300., unit: MouseScrollUnit::Line }), ..drag };
        orbit(&mut cam, drag, &keys(&[]), &keyboard_tuning(260.));
        assert_eq!(cam.distance, 1.2);
    }

    #[test]
    fn tuning_without_keyboard_or_pitch_leaves_them_to_the_game() {
        // 只有右键偏航与滚轮距离，俯仰由游戏按距离给出，滚轮不封顶帧间隔。
        let tuning = OrbitTuning { keyboard: false, yaw: 0.5f32.to_radians(), pitch: 0., zoom: 450., zoom_dt_cap: f32::INFINITY, distance: (3., 14.), pitch_range: (0., 0.) };
        let mut cam = Orbit { yaw: 0., pitch: 0.3, distance: 8. };
        let input = OrbitInput { controls: true, panel_open: false, free_camera: true, drag: true, airborne: false, motion: Vec2::new(10., 500.), scroll: Some(MouseScroll { delta: 1., unit: MouseScrollUnit::Line }), dt: 0.01 };
        orbit(&mut cam, input, &keys(&[KeyQ]), &tuning);
        assert!((cam.yaw + 10. * 0.5f32.to_radians()).abs() < 1e-6, "键盘不参与转向");
        assert_eq!(cam.pitch, 0.3, "俯仰保持游戏给的值");
        assert!((cam.distance - 3.5).abs() < 1e-4, "按整帧间隔推进 {}", cam.distance);
    }

    #[test]
    fn place_puts_the_camera_on_the_orbit_around_the_target() {
        let center = Vec3::new(1., 2., -3.);
        let placed = place(center, &Orbit { yaw: 0., pitch: 0., distance: 5. });
        assert!(placed.translation.abs_diff_eq(center + Vec3::Z * 5., 1e-5));
        assert!(placed.forward().abs_diff_eq((center - placed.translation).normalize(), 1e-5));
    }

    #[test]
    fn follow_snaps_behind_on_move_and_settles_when_unchanged() {
        let mut state = Follow::default();
        let mut cam = Orbit { yaw: 0., pitch: 0., distance: 8. };
        let mut camera = Transform::IDENTITY;
        let center = Vec3::new(10., 1.6, -10.);
        let input = FollowInput { center, facing: 1., auto_behind: true, drag: false, scripted: false, moving: false, world_changed: false, dt: 1. / 60. };
        let placed = follow(&mut state, &mut cam, &camera, input, |_, _| None).expect("首帧摆放镜头");
        // 角色开始移动时镜头转到身后，并直接到位。
        assert_eq!(cam.yaw, 1.);
        assert!(placed.translation.distance(center + Quat::from_rotation_y(1.) * Vec3::Z * 8.) < 1e-4);
        camera = placed;
        // 画面不变时不再更新相机。
        let input = FollowInput { center, facing: 1., auto_behind: true, drag: false, scripted: false, moving: true, world_changed: false, dt: 1. / 60. };
        assert!(follow(&mut state, &mut cam, &camera, input, |_, _| None).is_none());
        // 被遮挡时镜头平滑停在遮挡点，探针变化后重新摆放。
        // 被遮挡时每帧按 5 倍帧间隔的比例靠近遮挡点，五秒内到位。
        let blocked = center + Vec3::Z * 4.;
        for _ in 0..300 {
            let input = FollowInput { center, facing: 1., auto_behind: true, drag: false, scripted: false, moving: true, world_changed: true, dt: 1. / 60. };
            camera = follow(&mut state, &mut cam, &camera, input, |_, _| Some(blocked)).unwrap_or(camera);
        }
        assert!(camera.translation.distance(blocked) < 0.01, "遮挡后的镜头 {}", camera.translation);
        assert!(camera.translation.z > center.z, "镜头没有停在遮挡点靠角色一侧");
    }

    #[test]
    fn follow_keeps_scripted_or_dragged_camera_away_from_auto_behind() {
        let mut state = Follow::default();
        let mut cam = Orbit { yaw: 0.3, pitch: 0., distance: 6. };
        let camera = Transform::IDENTITY;
        let input = FollowInput { center: Vec3::ZERO, facing: 2., auto_behind: true, drag: true, scripted: false, moving: false, world_changed: false, dt: 1. / 60. };
        follow(&mut state, &mut cam, &camera, input, |_, _| None);
        // 拖动时朝向变了也不自动跟到身后，镜头按现有偏航摆放。
        assert!(cam.yaw.abs() < 0.3 + 1e-6);
    }
}

mod touches;
pub use touches::{OrbitTouches, ZoomSmoothing};
