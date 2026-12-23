//! 世界时间、天象与天气的客户端共用部分。
//!
//! 引擎持有与协议无关的环境快照模型、版本去重与插值，以及把当前环境帧应用到场景的
//! 系统：太阳方向与色温、天空、降雨、区域雾与天气雾的融合、天空盒替换。各游戏负责
//! 自己的消息号、协议类型、会话收发、地图清理和界面文案。

use crate::world_environment::{EnvironmentRain, EnvironmentSky, Frame, rain_mesh, sky_mesh};
use bevy::{light::Skybox, platform::time::Instant, prelude::*};
use std::io;

#[derive(Clone, Copy, Debug)]
pub struct Sky {
    pub sun: Vec3,
    pub moon: Vec3,
    pub pole: Vec3,
    pub meridian: Vec3,
    pub moon_phase: f32,
}

impl Sky {
    pub fn valid(self) -> bool {
        [self.sun, self.moon, self.pole, self.meridian].iter().all(|v| (v.length_squared() - 1.).abs() < 0.001)
            && (0. ..=1.).contains(&self.moon_phase)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Layers {
    pub cloud: f32,
    pub rain: f32,
    pub fog: f32,
    pub snow: f32,
}

impl Layers {
    pub fn value(self) -> Vec4 { Vec4::new(self.cloud, self.rain, self.fog, self.snow) }

    pub fn valid(self) -> bool { self.value().to_array().iter().all(|v| (0. ..=1.).contains(v)) }
}

/// 地表湿度和积雪覆盖，彼此独立，范围均为 0～1。
#[derive(Clone, Copy, Debug, Default)]
pub struct GroundWeather {
    pub wetness: f32,
    pub snow_cover: f32,
}

impl GroundWeather {
    fn value(self) -> Vec2 { Vec2::new(self.wetness, self.snow_cover) }

    fn valid(self) -> bool { self.value().to_array().iter().all(|v| (0. ..=1.).contains(v)) }
}

#[derive(Clone, Copy, Debug)]
pub struct Weather {
    pub start: i64,
    pub end: i64,
    pub next: i64,
    pub from: Layers,
    pub to: Layers,
    pub ground_from: GroundWeather,
    pub ground_to: GroundWeather,
}

impl Weather {
    pub fn valid(self) -> bool {
        self.start < self.end && self.end < self.next && self.from.valid() && self.to.valid()
            && self.ground_from.valid() && self.ground_to.valid()
    }
}

/// 某张地图或副本实例的完整环境快照。字段含义与服务端约定一致，协议编码由游戏侧负责。
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub map: i32,
    pub instance: i64,
    pub revision: i64,
    pub sampled_ms: i64,
    pub game_seconds: f64,
    pub rate: f64,
    pub fixed_scene: bool,
    pub sky: Option<Sky>,
    pub next_sky: Option<Sky>,
    pub next_sky_seconds: f64,
    pub weather: Option<Weather>,
    pub seed: u64,
    pub digest: String,
    pub sent_ms: i64,
    pub next_weather: Vec<Weather>,
}

/// 当地随机天气实际演进到新阶段的通知。
#[derive(Clone, Copy, Debug)]
pub struct Notice {
    pub map: i32,
    pub instance: i64,
    pub revision: i64,
    pub start: i64,
    pub target: Layers,
}

/// 当前地图实例的环境状态：按版本去重、按现实时间推算游戏时间并插值出环境帧。
#[derive(Default)]
pub struct State {
    location: Option<(i32, i64)>,
    current: Option<(Snapshot, Instant, f64)>,
    last_notice: Option<(i64, i64)>,
}

impl State {
    pub fn enter(&mut self, map: i32, instance: Option<i64>) {
        self.location = instance.map(|serial| (map, serial));
        self.current = None;
        self.last_notice = None;
    }

    /// 接收一份快照。旧地图、旧实例和旧版本的快照直接丢弃，不覆盖当前环境。
    pub fn apply(&mut self, next: Snapshot) -> io::Result<()> {
        if self.location != Some((next.map, next.instance)) { return Ok(()); }
        let previous = self.current.as_ref();
        if previous.is_some_and(|(s, _, _)| (s.revision, s.sampled_ms) >= (next.revision, next.sampled_ms)) {
            return Ok(());
        }
        let valid_sky = next.sky.zip(next.next_sky).is_some_and(|(a, b)| a.valid() && b.valid());
        let valid_weather = next.weather.is_some_and(|first| first.valid()
            && next.game_seconds >= first.start as f64 && next.game_seconds < first.next as f64
            && std::iter::once(&first).chain(&next.next_weather).zip(&next.next_weather)
                .all(|(a, b)| b.valid() && a.next == b.start));
        if next.revision <= 0 || !next.game_seconds.is_finite()
            || !(0. ..=3600.).contains(&next.rate) || next.sent_ms < next.sampled_ms
            || (!next.fixed_scene && !(valid_sky && valid_weather && next.next_sky_seconds.is_finite()
                && next.next_sky_seconds >= next.game_seconds))
        {
            return Err(io::Error::other(format!("地图 {} 实例 {} 的环境快照无效", next.map, next.instance)));
        }
        let estimate = next.game_seconds + (next.sent_ms - next.sampled_ms) as f64 * 0.001 * next.rate;
        let estimate = previous.filter(|(s, _, _)| s.revision == next.revision)
            .map_or(estimate, |(_, received, anchor)| estimate.max(anchor + received.elapsed().as_secs_f64() * next.rate));
        if previous.is_none_or(|(s, _, _)| s.revision != next.revision || s.weather.map(|w| w.start) != next.weather.map(|w| w.start)) {
            info!("环境快照 地图 {} 实例 {} 版本 {} 时间秒 {:.3} 倍率 {} 固定 {} 种子 {} 配置 {}",
                next.map, next.instance, next.revision, next.game_seconds, next.rate, next.fixed_scene, next.seed, next.digest);
        }
        self.current = Some((next, Instant::now(), estimate));
        Ok(())
    }

    /// 校验一条天气通知。返回通过校验的通知，由游戏决定如何提示玩家。
    pub fn notice(&mut self, notice: Notice) -> Option<Notice> {
        let Some((snapshot, _, _)) = &self.current else { return None };
        let key = (notice.revision, notice.start);
        if self.location != Some((notice.map, notice.instance)) || snapshot.revision != notice.revision
            || snapshot.fixed_scene || self.last_notice.is_some_and(|last| last >= key) || !notice.target.valid()
            || !snapshot.weather.iter().chain(&snapshot.next_weather)
                .any(|phase| phase.start == notice.start && phase.to.value() == notice.target.value())
        {
            return None;
        }
        self.last_notice = Some(key);
        let layers = notice.target;
        info!("当地天气变化 地图 {} 实例 {} 版本 {} 阶段 {} 云 {:.2} 雨 {:.2} 雾 {:.2} 雪 {:.2}",
            notice.map, notice.instance, notice.revision, notice.start, layers.cloud, layers.rain, layers.fog, layers.snow);
        Some(notice)
    }

    /// 由当前快照推算的游戏时刻。固定场景也保留世界时钟。
    pub fn game_seconds(&self) -> Option<f64> {
        let (snapshot, received, anchor) = self.current.as_ref()?;
        Some(anchor + received.elapsed().as_secs_f64() * snapshot.rate)
    }

    /// 当前环境帧。固定场景没有天象和天气，返回空。
    pub fn sample(&self) -> Option<Frame> {
        let (s, _, _) = self.current.as_ref()?;
        let sky = s.sky?;
        let target = s.next_sky?;
        let now = self.game_seconds()?;
        let interval = s.next_sky_seconds - s.game_seconds;
        let t = if interval > 0. { ((now - s.game_seconds) / interval).clamp(0., 1.) as f32 } else { 0. };
        let first = s.weather?;
        let weather = std::iter::once(&first).chain(&s.next_weather).take_while(|w| w.start as f64 <= now).last().unwrap_or(&first);
        let blend = ((now - weather.start as f64) / (weather.end - weather.start) as f64).clamp(0., 1.) as f32;
        let ground_progress = ((now - weather.start as f64) / (weather.next - weather.start) as f64).clamp(0., 1.) as f32;
        let blend = blend * blend * (3. - 2. * blend);
        Some(Frame {
            sun: sky.sun.lerp(target.sun, t).normalize(),
            moon: sky.moon.lerp(target.moon, t).normalize(),
            pole: sky.pole,
            meridian: sky.meridian.lerp(target.meridian, t).normalize(),
            moon_phase: (sky.moon_phase + ((target.moon_phase - sky.moon_phase + 0.5).rem_euclid(1.) - 0.5) * t).rem_euclid(1.),
            weather: weather.from.value().lerp(weather.to.value(), blend),
            ground: weather.ground_from.value().lerp(weather.ground_to.value(), ground_progress),
            game_seconds: now,
        })
    }
}

/// 场景里的主方向光。环境帧负责它的方向、色温和强度。
#[derive(Component)]
pub struct SceneSun;

/// 需要同步天空、降雨和雾的视图，含水面反射相机。
#[derive(Component)]
pub struct EnvironmentView;

/// 主相机视图，降雨体积跟随它的位置。
#[derive(Component)]
pub struct EnvironmentMain;

/// 引擎生成的天空与降雨实体。游戏按地图清理场景时一并处理。
#[derive(Component)]
pub struct EnvironmentScenery;

#[derive(Component)]
pub struct StoredSkybox(pub Skybox);

/// 当前环境帧。游戏每帧从自己的会话状态写入，引擎系统只读。
#[derive(Resource, Default)]
pub struct EnvironmentFrame(pub Option<Frame>);

impl EnvironmentFrame {
    pub fn ground_material(&self) -> Vec4 {
        self.0.map_or(Vec4::ZERO, |frame| Vec4::new(frame.ground.x.max(0.12 * frame.weather.y), frame.ground.y, frame.weather.y, 0.))
    }
}

/// 区域雾当前值 `[红, 绿, 蓝, 起始距离, 结束距离]`，由游戏按地图和分区计算。
#[derive(Resource)]
pub struct FogBaseline(pub [f32; 5]);

/// 有环境帧时收起地图原天空盒，改用按天象绘制的天空；环境帧消失后恢复。
pub fn replace_skybox(
    mut commands: Commands,
    frame: Res<EnvironmentFrame>,
    views: Query<(Entity, Option<&Skybox>, Option<&StoredSkybox>), With<EnvironmentView>>,
) {
    let dynamic = frame.0.is_some();
    for (entity, original, stored) in &views {
        if dynamic {
            if let Some(original) = original {
                commands.entity(entity).insert(StoredSkybox(original.clone())).remove::<Skybox>();
            }
        } else if let Some(stored) = stored {
            let mut view = commands.entity(entity);
            if original.is_none() { view.insert(stored.0.clone()); }
            view.remove::<StoredSkybox>();
        }
    }
}

/// 按当前环境帧推进方向光、环境光、天空和降雨。
pub fn render(
    roof: Option<Res<crate::roof::WeatherRoof>>,
    mut commands: Commands,
    frame: Res<EnvironmentFrame>,
    time: Res<Time<Real>>,
    camera: Single<&Transform, With<EnvironmentMain>>,
    sun: Single<(&mut DirectionalLight, &mut Transform), (With<SceneSun>, Without<EnvironmentMain>)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut skies: ResMut<Assets<EnvironmentSky>>,
    mut rains: ResMut<Assets<EnvironmentRain>>,
    sky_entities: Query<(Entity, &MeshMaterial3d<EnvironmentSky>)>,
    rain_entities: Query<(Entity, &MeshMaterial3d<EnvironmentRain>)>,
    mut ambient: ResMut<GlobalAmbientLight>,
    mut base: Local<Option<(Color, f32, Quat, Color, f32)>>,
) {
    let (mut light, mut transform) = sun.into_inner();
    let Some(frame) = frame.0 else {
        for (entity, _) in &sky_entities { commands.entity(entity).despawn(); }
        for (entity, _) in &rain_entities { commands.entity(entity).despawn(); }
        if let Some((color, strength, rotation, ambient_color, ambient_strength)) = base.take() {
            light.color = color;
            light.illuminance = strength;
            transform.rotation = rotation;
            ambient.color = ambient_color;
            ambient.brightness = ambient_strength;
        }
        return;
    };
    let baseline = base.get_or_insert((light.color, light.illuminance, transform.rotation, ambient.color, ambient.brightness));
    let day = frame.daylight();
    let overcast = 1. - frame.weather.x * 0.63;
    let moonlight = (1. - (frame.moon_phase * std::f32::consts::TAU).cos()) * 0.5 * frame.moon.y.max(0.);
    let source = if frame.sun.y > 0. { frame.sun } else { frame.moon };
    // 方向光的本地 -Z 指向地面。用备用上轴避开天顶时的退化。
    transform.rotation = Transform::IDENTITY.looking_to(-source, if source.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y }).rotation;
    light.color = if frame.sun.y > 0. {
        Color::linear_rgb(1., 0.49 + 0.51 * day, 0.28 + 0.72 * day)
    } else {
        Color::linear_rgb(0.54, 0.67, 1.)
    };
    light.illuminance = baseline.1 * (frame.sun.y.max(0.).sqrt() * overcast + moonlight * 0.031 * overcast);
    ambient.color = Color::linear_rgb(0.49 + day * 0.51, 0.64 + day * 0.36, 1.);
    ambient.brightness = baseline.4 * (0.34 + 0.66 * day) * (0.67 + 0.33 * overcast);
    if let Some((_, handle)) = sky_entities.iter().next() {
        if let Some(mut material) = skies.get_mut(&handle.0) { *material = frame.sky_material(); }
    } else {
        let material = skies.add(frame.sky_material());
        commands.spawn((Name::new("世界天空"), EnvironmentScenery, sky_mesh(&mut meshes, material)));
    }
    let rain = frame.weather.y;
    let snow = frame.weather.w;
    if rain <= 0. && snow <= 0. {
        for (entity, _) in &rain_entities { commands.entity(entity).despawn(); }
        return;
    }
    let volume = (camera.translation + Vec3::Y * 4.).extend(rain);
    let motion = Vec4::new(time.elapsed_secs_f64().rem_euclid(336.) as f32, 0.24 + day * 0.76, snow, 0.);
    let rain_material = EnvironmentRain {
        volume, motion,
        roof_grid: roof.as_ref().map_or(Vec4::ZERO, |r| r.grid),
        roof: roof.and_then(|r| r.image.clone()),
    };
    if let Some((_, handle)) = rain_entities.iter().next() {
        if let Some(mut material) = rains.get_mut(&handle.0) { *material = rain_material; }
    } else {
        let material = rains.add(rain_material);
        commands.spawn((Name::new("地图降水"), EnvironmentScenery, rain_mesh(&mut meshes, material)));
    }
}

/// 把区域雾与天气雾按权重融合后写入所有视图。
pub fn apply_fog(
    frame: Res<EnvironmentFrame>,
    baseline: Res<FogBaseline>,
    mut views: Query<&mut DistanceFog, With<EnvironmentView>>,
) {
    let fog = frame.0.map_or(0., |frame| frame.weather.z);
    let [r, g, b, start, end] = baseline.0;
    // 保留各地图区域雾差异。夜间让风景与动态天空共用冷色，雨雾不再把远景抬到日间亮度。
    let day = frame.0.map_or(1., |frame| frame.daylight());
    let tint = Vec3::new(0.09, 0.13, 0.24).lerp(Vec3::ONE, day);
    let color = Vec3::new(r, g, b).lerp(Vec3::new(0.64, 0.69, 0.74), fog) * tint;
    for mut view in &mut views {
        view.color = Color::srgb(color.x, color.y, color.z);
        view.falloff = bevy::pbr::FogFalloff::Linear { start: start.lerp(2., fog), end: end.lerp(36., fog) };
    }
}

#[test]
fn snowy_ground_advances_for_the_entire_weather_phase() {
    let mut state = State::default();
    state.enter(1, Some(2));
    let sky = Sky { sun: Vec3::Y, moon: Vec3::Z, pole: Vec3::X, meridian: Vec3::Z, moon_phase: 0.25 };
    let snowfall = Layers { cloud: 0.8, rain: 0., fog: 0.2, snow: 0.75 };
    let weather = Weather {
        start: 100, end: 110, next: 200, from: snowfall, to: snowfall,
        ground_from: GroundWeather { wetness: 0.2, snow_cover: 0.1 },
        ground_to: GroundWeather { wetness: 0., snow_cover: 0.7 },
    };
    state.apply(Snapshot {
        map: 1, instance: 2, revision: 1, sampled_ms: 0, game_seconds: 150., rate: 0.,
        fixed_scene: false, sky: Some(sky), next_sky: Some(sky), next_sky_seconds: 150.,
        weather: Some(weather), seed: 1, digest: String::new(), sent_ms: 0, next_weather: Vec::new(),
    }).unwrap();
    let frame = state.sample().unwrap();
    assert_eq!(frame.weather.w, 0.75);
    assert!(frame.ground.abs_diff_eq(Vec2::new(0.1, 0.4), 0.0001));
    state.enter(3, Some(4));
    assert_eq!(EnvironmentFrame(state.sample()).ground_material(), Vec4::ZERO);
}

#[test]
fn leaving_weather_removes_rain_and_restores_both_skies() {
    let mut app = App::new();
    app.init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<EnvironmentSky>>()
        .init_resource::<Assets<EnvironmentRain>>()
        .init_resource::<GlobalAmbientLight>()
        .init_resource::<Time<Real>>()
        .insert_resource(FogBaseline([0.2, 0.3, 0.4, 10., 150.]))
        .insert_resource(EnvironmentFrame(Some(Frame {
            sun: Vec3::Y, moon: Vec3::Z, pole: Vec3::X, meridian: Vec3::Z,
            moon_phase: 0.25, weather: Vec4::new(0.85, 0.72, 0.65, 0.), ground: Vec2::new(0.6, 0.), game_seconds: 0.,
        })))
        .add_systems(Update, (render, replace_skybox, apply_fog).chain());
    let world = app.world_mut();
    world.spawn((DirectionalLight::default(), SceneSun));
    let main = world.spawn((Transform::default(), EnvironmentMain, EnvironmentView,
        Skybox { brightness: 400., ..default() }, DistanceFog::default())).id();
    let reflection = world.spawn((EnvironmentView, Skybox { brightness: 300., ..default() }, DistanceFog::default())).id();
    app.update();

    let world = app.world_mut();
    let mut weather_objects = world.query_filtered::<Entity, With<EnvironmentScenery>>();
    assert_eq!(weather_objects.iter(world).count(), 2, "雨天应同时有天空和雨源");
    for view in [main, reflection] {
        assert!(world.get::<Skybox>(view).is_none(), "动态天空应收起原天空盒");
        assert!(world.get::<StoredSkybox>(view).is_some(), "原天空盒应保留以供离场恢复");
    }

    world.resource_mut::<EnvironmentFrame>().0 = None;
    app.update();
    let world = app.world_mut();
    assert_eq!(weather_objects.iter(world).count(), 0, "进入固定环境必须回收动态天空和雨源");
    for (view, brightness) in [(main, 400.), (reflection, 300.)] {
        assert!(world.get::<StoredSkybox>(view).is_none());
        assert_eq!(world.get::<Skybox>(view).unwrap().brightness, brightness);
        assert!(matches!(world.get::<DistanceFog>(view).unwrap().falloff, FogFalloff::Linear { start: 10., end: 150. }));
    }
}
