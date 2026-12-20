use crate::{
    climate::Forecast,
    route::{Path, SPEED, Walk},
};
use bevy::prelude::*;
use bevy_mmo_kit::{
    camera,
    environment::EnvironmentFrame,
    view::{FocusTarget, MainCamera},
};
use std::f32::consts::TAU;

const OPEN: f32 = 9.;
const ORBIT: f32 = 13.;
const RAMP: f32 = 0.55;

#[derive(Resource, Default)]
pub struct Tour {
    t: f32,
    paused: bool,
    pub runner: usize,
    pub distance: f32,
    pub weight: f32,
    pub on_road: bool,
    pub position: Vec3,
    pub yaw: f32,
}

fn smooth(t: f32) -> f32 {
    let u = t.clamp(0., 1.);
    u * u * (3. - 2. * u)
}

// 匀速段与两端的加减速按时间积分。动作相位跟路程走，停下再转待机。
fn leg(t: f32, length: f32) -> (f32, f32) {
    let duration = length / SPEED + RAMP;
    let edge = t.min(duration - t).max(0.);
    let speed = (edge / RAMP).min(1.);
    let d = if edge < RAMP { 0.5 * speed * edge } else { edge - 0.5 * RAMP };
    let distance = if t < duration * 0.5 { SPEED * d } else { length - SPEED * d };
    (distance, smooth(speed))
}

fn orbit_start(path: &Path) -> f32 {
    OPEN + path.stop / SPEED + RAMP
}
fn pond_start(path: &Path) -> f32 {
    OPEN + path.length / SPEED + 2. * RAMP + ORBIT
}

pub fn move_camera(
    time: Res<Time>,
    walk: Res<Walk>,
    keys: Res<ButtonInput<KeyCode>>,
    mut tour: ResMut<Tour>,
    mut camera: Single<&mut Transform, With<MainCamera>>,
    mut focus: Single<&mut Transform, (With<FocusTarget>, Without<MainCamera>)>,
) {
    let path = &walk.paths[tour.runner];
    let pond = pond_start(path);
    if keys.just_pressed(KeyCode::Space) {
        tour.paused = !tour.paused;
    }
    for (key, start, paused) in [
        (KeyCode::Digit1, 0., true),
        (KeyCode::Digit2, pond, true),
        (KeyCode::Digit3, pond + 10., true),
        (KeyCode::Digit4, OPEN, false),
        (KeyCode::Digit5, orbit_start(path), false),
    ] {
        if keys.just_pressed(key) {
            tour.t = start;
            tour.paused = paused;
        }
    }
    if !tour.paused {
        tour.t += time.delta_secs();
        if tour.t >= pond + 20. {
            tour.t -= pond + 20.;
            tour.runner ^= 1;
        }
    }
    let path = &walk.paths[tour.runner];
    let t = tour.t;
    let pond = pond_start(path);
    tour.on_road = (OPEN..pond).contains(&t);
    let (eye, target) = if t < OPEN {
        let target = walk.position(crate::route::HOME[1]) + Vec3::new(0., 0.99, -0.2);
        let swing = (t / OPEN * 2.8 - 1.4).sin();
        let eye = target + Vec3::new(1.8 * swing, 0.54 + 0.45 * swing, 4.35 + 0.56 * swing);
        (eye, target)
    } else if t < pond {
        let around = t - orbit_start(path);
        let (d, weight) = if around < 0. {
            leg(t - OPEN, path.stop)
        } else if around < ORBIT {
            (path.stop, 0.)
        } else {
            let (d, w) = leg(around - ORBIT, path.length - path.stop);
            (d + path.stop, w)
        };
        let feet = walk.position(path.at(d));
        let yaw = path.yaw(d, 0.4);
        tour.distance = d;
        tour.weight = weight;
        tour.position = feet;
        tour.yaw = yaw;

        // 远近变化与方位共用同一条连续曲线。转到正面时抬高注视点，停在脸和上身。
        let phase = smooth(around / ORBIT);
        let close = (0.5 - 0.5 * (TAU * phase).cos()).powi(2);
        let travel = (d - path.stop) * 0.135;
        let swing = travel.sin();
        let azimuth = path.yaw(d, 2.1) + swing * 0.46 + TAU * phase;
        let pitch = 0.30 + 0.12 * swing - 0.245 * close;
        let radius = (5.6 + 1.45 * swing).lerp(1.36, close);
        let target = feet + Vec3::Y * (1.14 + 0.24 * close);
        let proposed = target + camera::offset(azimuth, pitch, radius);
        let eye = walk.ground.probe(&walk.solids, target, proposed).unwrap_or(proposed);
        (eye, target)
    } else if t < pond + 10. {
        let u = (t - pond) / 10.;
        (Vec3::new(473. - 2. * u, 156. - u, -99. - u), Vec3::new(465., 152. + 1.8 * u, -94.))
    } else {
        let u = (t - pond - 10.) / 10.;
        (Vec3::new(504. - 10. * u, 184. - 7. * u, -107.), Vec3::new(495., 163., -65.))
    };
    focus.translation = target;
    camera.set_if_neq(Transform::from_translation(eye).looking_at(target, Vec3::Y));
}

#[derive(Component)]
pub struct Caption;

#[derive(Component)]
pub struct Readout;

pub fn caption(mut commands: Commands) {
    let root = commands
        .spawn((
            Caption,
            Node {
                position_type: PositionType::Absolute,
                left: px(24),
                top: px(22),
                flex_direction: FlexDirection::Column,
                row_gap: px(5),
                padding: UiRect::axes(px(15), px(10)),
                border: UiRect::left(px(2)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.025, 0.05, 0.063, 0.76)),
            BorderColor::all(Color::srgb(0.94, 0.76, 0.46)),
        ))
        .id();
    commands.spawn((ChildOf(root), Text::new("W O L O N G   /   V I L L A G E"), TextFont { font_size: FontSize::Px(12.), ..default() }, TextColor(Color::srgb(1., 0.84, 0.56))));
    commands.spawn((ChildOf(root), Readout, Text::new(""), TextFont { font_size: FontSize::Px(16.), ..default() }, TextColor(Color::WHITE)));
}

pub fn status(
    mut commands: Commands,
    time: Res<Time<Real>>,
    frame: Res<EnvironmentFrame>,
    forecast: Res<Forecast>,
    mut text: Single<&mut Text, With<Readout>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut caption: Single<&mut Visibility, With<Caption>>,
    mut exit: MessageWriter<AppExit>,
    mut timer: Local<(f64, u32)>,
) {
    if keys.just_pressed(KeyCode::Escape) {
        exit.write(AppExit::Success);
    }
    if keys.just_pressed(KeyCode::KeyH) {
        **caption = if **caption == Visibility::Hidden { Visibility::Inherited } else { Visibility::Hidden };
    }
    if keys.just_pressed(KeyCode::F12) {
        bevy_mmo_kit::capture::save(&mut commands, None, format!("wolong-{}.png", time.elapsed().as_millis()));
    }
    let Some(frame) = frame.0 else { return };
    timer.1 += 1;
    let elapsed = time.elapsed_secs_f64() - timer.0;
    if elapsed < 0.5 {
        return;
    }
    let seconds = frame.game_seconds as u64 % 86400;
    let fps = f64::from(timer.1) / elapsed;
    text.0 = format!("{:02}:{:02}  10x   {}   {:.0} fps", seconds / 3600, seconds / 60 % 60, forecast.climate.label(), fps);
    *timer = (time.elapsed_secs_f64(), 0);
}

#[derive(Resource)]
pub struct CaptureDir(pub std::path::PathBuf);

/// 只在明确指定截图目录时运行。沿用正常的镜头、时钟、天气和渲染调度。
pub fn capture(
    mut commands: Commands,
    dir: Res<CaptureDir>,
    walk: Res<Walk>,
    mut shot: Local<Option<usize>>,
    tour: Res<Tour>,
    time: Res<Time<Real>>,
    frame: Res<EnvironmentFrame>,
    forecast: Res<Forecast>,
    mut sequence: Local<u32>,
    mut sample: Local<(f64, u32)>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(frame) = frame.0 else { return };
    let progress = tour.t - orbit_start(&walk.paths[tour.runner]);
    if (ORBIT * 0.5..ORBIT).contains(&progress) && *shot != Some(tour.runner) {
        let portrait = dir.0.join(format!("portrait-{}.png", tour.runner));
        bevy_mmo_kit::capture::save(&mut commands, None, portrait.to_string_lossy());
        *shot = Some(tour.runner);
    }
    let seconds = time.elapsed_secs_f64();
    sample.1 += 1;
    let next = 4 + *sequence * 5;
    if seconds < f64::from(next) {
        return;
    }
    if next > 154 {
        exit.write(AppExit::Success);
        return;
    }
    let elapsed = seconds - sample.0;
    println!(
        "实测 {seconds:.3} 秒，世界 {:.3} 秒，{:?}，天空 {:?}，地表 {:?}，帧 {}，间隔 {elapsed:.3} 秒",
        frame.game_seconds, forecast.climate, frame.weather, frame.ground, sample.1
    );
    *sample = (seconds, 0);
    println!("分镜 {:.2} 秒，角色 {}，巡村 {}，路程 {:.2} 米，跑步权重 {:.2}", tour.t, tour.runner, tour.on_road, tour.distance, tour.weight);
    let file = dir.0.join(format!("wolong-{next:03}.png"));
    bevy_mmo_kit::capture::save(&mut commands, None, file.to_string_lossy());
    *sequence += 1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::village::Village;

    #[test]
    fn chase_and_orbit_both_actors() {
        let scene = Village::from_assets(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets"), "astc");
        let walk = Walk::load(&scene);
        let orbits = [0, 1].map(|index| orbit_start(&walk.paths[index]));
        let mut app = App::new();
        app.insert_resource(walk).init_resource::<Tour>().init_resource::<ButtonInput<KeyCode>>().insert_resource(Time::<()>::default()).add_systems(Update, move_camera);
        let camera = app.world_mut().spawn((MainCamera, Transform::default())).id();
        let target = app.world_mut().spawn((FocusTarget { height: 0. }, Transform::default())).id();
        for (i, start) in orbits.into_iter().enumerate() {
            let mut near = f32::INFINITY;
            let mut far = 0_f32;
            let mut min_chase = f32::INFINITY;
            let mut behind = 0;
            let mut moving = 0;
            let mut last_distance = 0.;
            let mut turn = 0.;
            let mut last = None;
            for frame in 0..(56 * 30) {
                let t = frame as f32 / 30.;
                *app.world_mut().resource_mut::<Tour>() = Tour { t, runner: i, paused: true, ..default() };
                app.update();
                let tour = app.world().resource::<Tour>();
                if !tour.on_road {
                    continue;
                }
                let eye = app.world().get::<Transform>(camera).unwrap().translation;
                let center = app.world().get::<Transform>(target).unwrap().translation;
                let arm = eye - center;
                let direction = arm.xz().normalize();
                assert!(arm.is_finite() && arm.length() > 0.5, "角色 {i} 镜头穿入人物 t={t}，偏移 {arm:?}");
                assert!(tour.distance >= last_distance && tour.distance - last_distance < 0.14);
                last_distance = tour.distance;
                if (start..start + ORBIT).contains(&t) {
                    near = near.min(arm.length());
                    far = far.max(arm.length());
                    if let Some(prev) = last {
                        turn += direction.angle_to(prev);
                    }
                    last = Some(direction);
                    assert_eq!(tour.weight, 0.);
                } else if tour.weight > 0.9 {
                    min_chase = min_chase.min(arm.length());
                    let rear = Vec2::new(tour.yaw.sin(), tour.yaw.cos());
                    moving += 1;
                    if direction.dot(rear) > 0.75 {
                        behind += 1;
                    }
                }
            }
            println!("角色 {i} 跟拍 {behind}/{moving}，最短跟距 {min_chase:.2}，环绕 {turn:.3} 弧度，镜头距离 {near:.2} 至 {far:.2}");
            assert!(turn.abs() > 6.2 && near < 1.5 && far > 5. && behind * 10 > moving * 9);
        }
    }
}
