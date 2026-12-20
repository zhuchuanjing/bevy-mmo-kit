use crate::{climate::Forecast, village::Village};
use bevy::prelude::*;
use bevy_mmo_kit::{
    environment::EnvironmentFrame,
    view::{FocusTarget, MainCamera},
};

#[derive(Default)]
pub struct Tour {
    position: f32,
    paused: bool,
}

pub fn move_camera(
    time: Res<Time>,
    village: Res<Village>,
    keys: Res<ButtonInput<KeyCode>>,
    mut tour: Local<Tour>,
    mut camera: Single<&mut Transform, With<MainCamera>>,
    mut focus: Single<&mut Transform, (With<FocusTarget>, Without<MainCamera>)>,
) {
    if keys.just_pressed(KeyCode::Space) {
        tour.paused = !tour.paused;
    }
    for (key, start) in [(KeyCode::Digit1, 0.), (KeyCode::Digit2, 16.), (KeyCode::Digit3, 26.)] {
        if keys.just_pressed(key) {
            tour.position = start;
            tour.paused = true;
        }
    }
    if !tour.paused {
        tour.position = (tour.position + time.delta_secs()) % 36.;
    }
    let t = tour.position;
    let (eye, target) = if t < 16. {
        let target = Vec3::new(529., village.height(529., -77.) + 0.97, -77.);
        let swing = (t * 0.19 - 1.4).sin();
        let eye = target + Vec3::new(1.8 * swing, 0.54 + 0.45 * swing, 4.35 + 0.56 * swing);
        (eye, target)
    } else if t < 26. {
        let u = (t - 16.) / 10.;
        (Vec3::new(473. - 2. * u, 156. - u, -99. - u), Vec3::new(465., 152. + 1.8 * u, -94.))
    } else {
        let u = (t - 26.) / 10.;
        (Vec3::new(510. + 9. * u, 174. - 6. * u, -96.), Vec3::new(499., 157., -64.))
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
    time: Res<Time<Real>>,
    frame: Res<EnvironmentFrame>,
    forecast: Res<Forecast>,
    mut sequence: Local<u32>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(frame) = frame.0 else { return };
    let seconds = time.elapsed_secs_f64();
    let next = 4 + *sequence * 5;
    if seconds < f64::from(next) {
        return;
    }
    if next > 154 {
        exit.write(AppExit::Success);
        return;
    }
    info!("实测 {:.3} 秒，世界 {:.3} 秒，{:?}，天空 {:?}，地表 {:?}", seconds, frame.game_seconds, forecast.climate, frame.weather, frame.ground);
    let file = dir.0.join(format!("wolong-{next:03}.png"));
    bevy_mmo_kit::capture::save(&mut commands, None, file.to_string_lossy());
    *sequence += 1;
}
