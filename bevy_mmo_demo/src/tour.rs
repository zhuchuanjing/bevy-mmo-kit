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

const MOON: f32 = 4.5;
const SKY: f32 = MOON + 4.5;
const GALAXY: f32 = (MOON + SKY) * 0.5;
const OPEN: f32 = SKY + 3.;
pub const PERIOD: f32 = 180.;
const ROAD_VIEW: f32 = -1.;
const ORBIT: f32 = 13.;
const CANTER: f32 = 6.;
const RAMP: f32 = 0.55;

#[derive(Resource, Default)]
pub struct Tour {
    pub t: f32,
    pub paused: bool,
    pub runner: usize,
    pub distance: f32,
    pub weight: f32,
    pub on_road: bool,
    pub riding: bool,
    pub position: Vec3,
    pub yaw: f32,
    pub hud: f32,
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
fn mount_at(path: &Path) -> f32 {
    orbit_start(path) + ORBIT
}

// 每个追尾段留出完整的游戏视角。镜头拉到角色侧面时，原版界面平滑淡出。
fn gameplay(base: camera::Orbit, height: f32, elapsed: f32, hud: &mut f32) -> (camera::Orbit, f32) {
    let t = elapsed.rem_euclid(48.);
    *hud = smooth(t / 0.6) * smooth((9. - t) / 0.8);
    let (mut orbit, mut h) = bevy_mmo_kit::trail::travelling(base, height, elapsed);
    if t < 9. {
        let k = if elapsed >= 48. && t < 1. { 1. - smooth(t) } else { smooth((t - 6.) / 3.) };
        orbit.yaw = base.yaw.lerp(orbit.yaw, k);
        orbit.pitch = 0.37f32.lerp(orbit.pitch, k);
        orbit.distance = (if height > 1.5 { 7.8f32 } else { 6.2f32 }).lerp(orbit.distance, k);
        h = height.lerp(h, k);
    }
    (orbit, h)
}

pub fn move_camera(
    time: Res<Time>,
    real_time: Res<Time<Real>>,
    bench: Option<Res<bevy_mmo_kit::benchmark::Benchmark>>,
    frame: Res<EnvironmentFrame>,
    walk: Res<Walk>,
    keys: Res<ButtonInput<KeyCode>>,
    mut tour: ResMut<Tour>,
    sight: Res<bevy_mmo_kit::scene::Sight>,
    mut framing: Local<bevy_mmo_kit::trail::Framing>,
    mut camera: Single<&mut Transform, With<MainCamera>>,
    mut focus: Single<&mut Transform, (With<FocusTarget>, Without<MainCamera>)>,
) {
    let path = &walk.paths[tour.runner];
    let ride_start = mount_at(path);
    let bench_scene = bench.as_deref().map(bevy_mmo_kit::benchmark::Benchmark::scene);
    if tour.is_added() && bench_scene == Some("shore") {
        tour.t = -2.;
        tour.paused = true;
    }
    if tour.is_added()
        && let Ok(raw) = std::env::var("WOLONG_RIDE_AT")
    {
        tour.t = ride_start + raw.parse::<f32>().expect("骑行起点应为米数").clamp(0., walk.rides[tour.runner].length) / CANTER;
    }
    if tour.is_added() && std::env::var_os("WOLONG_GROUND_VIEW").is_some() {
        tour.t = ROAD_VIEW;
        tour.paused = true;
    }
    if keys.just_pressed(KeyCode::Space) {
        tour.paused = !tour.paused;
        if tour.t < 0. {
            tour.t = SKY;
        }
    }
    for (key, start, paused) in [
        (KeyCode::Digit1, SKY, true),
        (KeyCode::Digit6, GALAXY, true),
        (KeyCode::Digit8, MOON * 0.5, true),
        (KeyCode::Digit7, ROAD_VIEW, true),
        (KeyCode::Digit2, -2., true),
        (KeyCode::Digit3, -3., true),
        (KeyCode::Digit9, ride_start, false),
        (KeyCode::Digit4, OPEN, false),
        (KeyCode::Digit5, orbit_start(path), false),
    ] {
        if keys.just_pressed(key) {
            tour.t = start;
            tour.paused = paused;
        }
    }
    if bench_scene == Some("route") {
        let cursor = OPEN + real_time.elapsed_secs();
        tour.t = cursor % PERIOD;
        tour.runner = (cursor / PERIOD) as usize % walk.paths.len();
        tour.paused = false;
    } else if !tour.paused {
        tour.t += time.delta_secs();
        if tour.t >= PERIOD {
            tour.t -= PERIOD;
            tour.runner ^= 1;
        }
    }
    let path = &walk.paths[tour.runner];
    let t = tour.t;
    let ride_start = mount_at(path);
    tour.riding = t >= ride_start;
    tour.hud = 0.;
    tour.on_road = t >= OPEN;
    if !tour.on_road {
        // 开场、固定机位、下一轮换人时，小地图始终指向场内正在待机的主角。
        tour.position = walk.position(crate::route::HOME[tour.runner]);
        tour.yaw = crate::route::HOME_YAW[tour.runner];
        tour.distance = 0.;
        tour.weight = 0.;
    }
    let (eye, target) = if t == -2. {
        (Vec3::new(473., 156., -99.), Vec3::new(465., 152., -94.))
    } else if t == -3. {
        (Vec3::new(504., 184., -107.), Vec3::new(495., 163., -65.))
    } else if t == ROAD_VIEW {
        let eye = walk.position(Vec2::new(528.8, 73.8)) + Vec3::Y * 1.15;
        let target = walk.position(Vec2::new(528.8, 76.5)) + Vec3::Y * 0.10;
        (eye, target)
    } else if t < MOON
        && let Some(sky) = frame.0
        && sky.moon.y > 0.08
    {
        let u = smooth(t / MOON);
        let eye = Vec3::new(497. + u * 3., 218., -74.);
        let ray = sky.moon + Vec3::new(0.11 + u * 0.18, -0.19, 0.);
        (eye, eye + ray * 86.)
    } else if t < SKY {
        // 从院落屋脊升向天球，仰角保持银河亮核与村庄轮廓同时入画。
        let u = smooth((t - MOON) / (SKY - MOON));
        let eye = Vec3::new(497. + u * 4., 169. + u * 4., -74.);
        let ray = Vec3::new(-0.27 + 0.42 * u, 0.36 + 0.15 * u, -1.);
        (eye, eye + ray * 86.)
    } else if t < OPEN {
        let target = walk.position(crate::route::HOME[1]) + Vec3::new(0., 0.99, -0.2);
        let swing = ((t - SKY) / (OPEN - SKY) * 2.8 - 1.4).sin();
        let eye = target + Vec3::new(1.8 * swing, 0.54 + 0.45 * swing, 4.35 + 0.56 * swing);
        (eye, target)
    } else if !tour.riding {
        let around = t - orbit_start(path);
        let (d, weight) = if around < 0. { leg(t - OPEN, path.stop) } else { (path.stop, 0.) };
        let feet = walk.position(path.at(d));
        let yaw = path.yaw(d, 0.4);
        tour.distance = d;
        tour.weight = weight;
        tour.position = feet;
        tour.yaw = yaw;

        // 远近变化与方位共用同一条连续曲线。转到正面时抬高注视点，停在脸和上身。
        let swing = ((d - path.stop) * 0.135).sin();
        let base = camera::Orbit { yaw: path.yaw(d, 2.1) + swing * 0.46, pitch: 0.30 + 0.12 * swing, distance: 5.6 + 1.45 * swing };
        let (lens, height) = if around < 0. {
            // 停下前回到追尾机位，接入环绕镜头。
            let (lens, h) = gameplay(base, 1.14, t - OPEN, &mut tour.hud);
            let k = smooth(-around / 4.);
            let angle = (lens.yaw - base.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
            (camera::Orbit { yaw: base.yaw + angle * k, pitch: base.pitch.lerp(lens.pitch, k), distance: base.distance.lerp(lens.distance, k) }, 1.14f32.lerp(h, k))
        } else {
            camera::portrait(base, 1.14, around / ORBIT)
        };
        let target = feet + Vec3::Y * height;
        let proposed = target + camera::offset(lens.yaw, lens.pitch, lens.distance);
        let eye = bevy_mmo_kit::trail::tour_eye(&walk.ground, &walk.solids, target, proposed).unwrap_or(proposed);
        (eye, target)
    } else {
        let path = &walk.rides[tour.runner];
        let elapsed = (t - ride_start).min(path.length / CANTER + RAMP);
        let (s, weight) = leg(elapsed, path.length * SPEED / CANTER);
        let d = (s * CANTER / SPEED).clamp(0., path.length);
        let feet = walk.position(path.at(d));
        tour.position = feet;
        tour.distance = d;
        tour.weight = weight;
        tour.yaw = path.yaw(d, 0.95);

        let yaw = path.yaw(d, 3.6) + 0.41 * (0.046 * d).sin();
        let pitch = 0.29 + 0.13 * (0.028 * d).sin();
        let range = 7.4 + 1.5 * (0.038 * d).sin();
        let (lens, height) = gameplay(camera::Orbit { yaw, pitch, distance: range }, 1.82, elapsed, &mut tour.hud);
        let target = feet + Vec3::Y * height;
        let proposed = target + camera::offset(lens.yaw, lens.pitch, lens.distance);
        (bevy_mmo_kit::trail::tour_eye(&walk.ground, &walk.solids, target, proposed).unwrap_or(proposed), target)
    };
    let (eye, target) = if t >= SKY { framing.place(&sight, &walk.ground, &walk.solids, target, eye, time.delta_secs()) } else { (eye, target) };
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
            Visibility::Hidden,
            Node {
                position_type: PositionType::Absolute,
                left: px(20),
                bottom: px(20),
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
    commands.spawn((ChildOf(root), Text::new("W O L O N G   /   V I L L A G E"), crate::hud::system_text(12.), TextColor(Color::srgb(1., 0.84, 0.56))));
    commands.spawn((ChildOf(root), Readout, Text::new(""), crate::hud::system_text(16.), TextColor(Color::WHITE)));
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
    target: Option<Res<bevy_mmo_kit::capture::CaptureTarget>>,
    walk: Res<Walk>,
    mut shot: Local<Option<usize>>,
    mut gameplay_shots: Local<[[bool; 2]; 2]>,
    mut skyline: Local<bool>,
    mut moon: Local<bool>,
    tour: Res<Tour>,
    time: Res<Time<Real>>,
    frame: Res<EnvironmentFrame>,
    forecast: Res<Forecast>,
    mut sequence: Local<u32>,
    mut sample: Local<(f64, u32)>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(frame) = frame.0 else { return };
    let texture = || target.as_ref().map(|target| target.0.clone());
    if (MOON * 0.5..MOON).contains(&tour.t) && !*moon {
        *moon = true;
        bevy_mmo_kit::capture::save(&mut commands, texture(), dir.0.join("moon.png").to_string_lossy());
    }
    if tour.t < GALAXY {
        *skyline = false;
    } else if tour.t < SKY && !*skyline {
        *skyline = true;
        bevy_mmo_kit::capture::save(&mut commands, texture(), dir.0.join(format!("sky-{}.png", tour.runner)).to_string_lossy());
    }
    let shot_taken = &mut gameplay_shots[tour.runner][usize::from(tour.riding)];
    if !*shot_taken && tour.hud == 1. && tour.distance >= if tour.riding { 22. } else { 16. } {
        let leg = if tour.riding { "ride" } else { "walk" };
        bevy_mmo_kit::capture::save(&mut commands, texture(), dir.0.join(format!("{leg}-{}.png", tour.runner)).to_string_lossy());
        *shot_taken = true;
    }
    let progress = tour.t - orbit_start(&walk.paths[tour.runner]);
    if (ORBIT * 0.5..ORBIT).contains(&progress) && *shot != Some(tour.runner) {
        let portrait = dir.0.join(format!("portrait-{}.png", tour.runner));
        bevy_mmo_kit::capture::save(&mut commands, texture(), portrait.to_string_lossy());
        *shot = Some(tour.runner);
    }
    let seconds = time.elapsed_secs_f64();
    sample.1 += 1;
    let next = 4 + *sequence * 5;
    if seconds < f64::from(next) {
        return;
    }
    if next > 184 {
        exit.write(AppExit::Success);
        return;
    }
    let elapsed = seconds - sample.0;
    println!(
        "实测 {seconds:.3} 秒，世界 {:.3} 秒，{:?}，天空 {:?}，地表 {:?}，帧 {}，间隔 {elapsed:.3} 秒",
        frame.game_seconds, forecast.climate, frame.weather, frame.ground, sample.1
    );
    *sample = (seconds, 0);
    println!("骑乘 {}，分镜 {:.2} 秒，角色 {}，巡村 {}，路程 {:.2} 米，跑步权重 {:.2}", tour.riding, tour.t, tour.runner, tour.on_road, tour.distance, tour.weight);
    let file = dir.0.join(format!("wolong-{next:03}.png"));
    bevy_mmo_kit::capture::save(&mut commands, texture(), file.to_string_lossy());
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
        app.insert_resource(crate::village::test_sight(&scene))
            .insert_resource(walk)
            .init_resource::<EnvironmentFrame>()
            .init_resource::<Tour>()
            .init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(Time::<()>::default())
            .init_resource::<Time<Real>>()
            .add_systems(Update, move_camera);
        let camera = app.world_mut().spawn((MainCamera, Transform::default())).id();
        let target = app.world_mut().spawn((FocusTarget { height: 0. }, Transform::default())).id();
        for (i, start) in orbits.into_iter().enumerate() {
            let mut near = f32::INFINITY;
            let mut far = 0_f32;
            let mut min_chase = f32::INFINITY;
            let mut behind = 0;
            let mut side = 0;
            let mut front = 0;
            let mut sky = 0;
            let mut moving = 0;
            let mut last_distance = 0.;
            let mut turn = 0.;
            let mut last = None;
            for frame in 0..(PERIOD as usize * 30) {
                let t = frame as f32 / 30.;
                *app.world_mut().resource_mut::<Tour>() = Tour { t, runner: i, paused: true, ..default() };
                app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(1. / 30.));
                app.update();
                let tour = app.world().resource::<Tour>();
                if !tour.on_road {
                    continue;
                }
                let eye = app.world().get::<Transform>(camera).unwrap().translation;
                let center = app.world().get::<Transform>(target).unwrap().translation;
                let arm = eye - center;
                let direction = arm.xz().normalize();
                let free = app.world().resource::<bevy_mmo_kit::scene::Sight>().clearance(center, eye);
                assert!(free + 0.002 >= arm.length(), "角色 {i} 镜头被挡 t={t} 可用距离 {free}，跟距 {}", arm.length());
                assert!(arm.is_finite() && arm.length() > 0.5, "角色 {i} 镜头穿入人物 t={t}，偏移 {arm:?}");
                if tour.riding {
                    assert!(tour.distance <= app.world().resource::<Walk>().rides[i].length);
                    continue;
                }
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
                    let dot = direction.dot(rear);
                    if dot.abs() < 0.4 {
                        side += 1;
                    }
                    if dot < -0.75 {
                        front += 1;
                    }
                    if arm.y < 0. {
                        sky += 1;
                    }
                    if dot > 0.75 {
                        behind += 1;
                    }
                }
            }
            println!("角色 {i} 追尾 {behind}/{moving}，侧跟 {side}，回望 {front}，仰拍 {sky}，最短跟距 {min_chase:.2}，环绕 {turn:.3} 弧度，镜头距离 {near:.2} 至 {far:.2}");
            assert!(min_chase >= 3., "角色 {i} 跟跑时镜头过近 {min_chase}");
            assert!(turn.abs() > 6.2 && near < 1.5 && far > 5. && behind > 75 && side > 50 && front > 50 && sky > 25);
        }
    }
}

#[test]
fn gameplay_shots_fade_before_side_views() {
    let mut opacity = 0.;
    for start in [0., 48., 96.] {
        for (offset, alpha) in [(0., 0.), (0.3, 0.5), (4., 1.), (8., 1.), (9., 0.), (21., 0.)] {
            gameplay(camera::Orbit::default(), 1.14, start + offset, &mut opacity);
            assert!((opacity - alpha).abs() < 0.001);
        }
    }
}
