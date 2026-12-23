use bevy::prelude::*;
use bevy_mmo_kit::{
    SnowMask,
    environment::{EnvironmentFrame, GroundWeather, Layers, Sky, Snapshot, State, Weather},
    grass::Grass,
    scene::{self, ExtendedTerrain, TerrainMaterial},
    surface::Surface,
};

pub const RATE: f64 = 10.;
const DAY: f64 = 86_400.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Climate {
    Clear,
    Mist,
    Rain,
    HeavyRain,
    Storm,
    Snow,
    Cloud,
}

impl Climate {
    const ALL: [Self; 7] = [Self::Clear, Self::Mist, Self::Rain, Self::HeavyRain, Self::Storm, Self::Snow, Self::Cloud];

    pub fn label(self) -> &'static str {
        match self {
            Self::Clear => "Clear",
            Self::Mist => "Mist",
            Self::Rain => "Rain",
            Self::HeavyRain => "Heavy rain",
            Self::Storm => "Downpour",
            Self::Snow => "Snow",
            Self::Cloud => "Overcast",
        }
    }

    fn conditions(self) -> (Layers, GroundWeather) {
        let [cloud, rain, fog, snow, wetness, snow_cover] = match self {
            Self::Clear => [0.12, 0., 0., 0., 0., 0.],
            Self::Mist => [0.48, 0., 0.86, 0., 0.36, 0.],
            Self::Rain => [0.67, 0.32, 0.15, 0., 0.43, 0.],
            Self::HeavyRain => [0.87, 0.72, 0.28, 0., 0.80, 0.],
            Self::Storm => [1., 1., 0.59, 0., 1., 0.],
            Self::Snow => [0.82, 0., 0.54, 1., 0.25, 0.94],
            Self::Cloud => [0.88, 0., 0.16, 0., 0.12, 0.],
        };
        (Layers { cloud, rain, fog, snow }, GroundWeather { wetness, snow_cover })
    }
}

#[derive(Resource)]
pub struct Forecast {
    state: State,
    rng: fastrand::Rng,
    bag: Vec<Climate>,
    weather: Weather,
    pub climate: Climate,
    revision: i64,
    next_sky: f64,
    cuts: TimeCuts,
    seed: u64,
}

fn sky(seconds: f64) -> Sky {
    let angle = ((seconds.rem_euclid(DAY) / DAY - 0.25) * std::f64::consts::TAU) as f32;
    let latitude = 32_f32.to_radians();
    let pole = Vec3::new(0., latitude.sin(), -latitude.cos());
    let meridian = Quat::from_axis_angle(pole, angle) * Vec3::X;
    let phase = (0.5 + seconds / (29.53 * DAY)).fract() as f32;
    let moon = Quat::from_axis_angle(pole, (0.5 - phase) * std::f32::consts::TAU) * meridian;
    Sky { sun: -meridian, moon, meridian, pole, moon_phase: phase }
}

impl Forecast {
    pub fn new(seed: u64) -> Self {
        let mut state = State::default();
        state.enter(1, Some(1));
        let climate = match std::env::var("WOLONG_WEATHER").as_deref() {
            Ok("rain") => Climate::Rain,
            Ok("heavy") => Climate::HeavyRain,
            Ok("storm") => Climate::Storm,
            Ok("snow") => Climate::Snow,
            Ok("mist") => Climate::Mist,
            Ok("cloud") => Climate::Cloud,
            Ok("clear") | Err(_) => Climate::Clear,
            Ok(other) => panic!("未知天气 {other}"),
        };
        let (from, ground_from) = climate.conditions();
        let hour = std::env::var("WOLONG_HOUR").map_or(21, |s| s.parse::<i64>().expect("WOLONG_HOUR 需要 0 至 23 的整数"));
        assert!((0..24).contains(&hour), "WOLONG_HOUR={hour} 超出范围");
        let start = hour * 3600 + 30 * 60;
        Self {
            state,
            seed,
            climate,
            rng: fastrand::Rng::with_seed(seed),
            bag: Vec::new(),
            revision: 1,
            next_sky: 0.,
            cuts: TimeCuts { manual: std::env::var_os("WOLONG_HOUR").is_some(), ..default() },
            weather: Weather {
                start,
                end: start + 60,
                next: start + if std::env::var_os("WOLONG_WEATHER").is_some() { 600 } else { 160 },
                from,
                to: from,
                ground_from,
                ground_to: ground_from,
            },
        }
    }

    fn advance(&mut self) {
        if self.bag.is_empty() {
            self.bag.extend(Climate::ALL);
            self.rng.shuffle(&mut self.bag);
            if self.bag.last() == Some(&self.climate) {
                self.bag.swap(0, Climate::ALL.len() - 1);
            }
        }
        self.climate = self.bag.pop().unwrap();
        let (to, ground_to) = self.climate.conditions();
        let start = self.weather.next;
        self.weather = Weather { start, end: start + 70, next: start + self.rng.i64(205..=235), from: self.weather.to, to, ground_from: self.weather.ground_to, ground_to };
    }

    fn cycle_rain(&mut self) {
        let Some(current) = self.state.sample() else { return };
        self.climate = match self.climate {
            Climate::Rain => Climate::HeavyRain,
            Climate::HeavyRain => Climate::Storm,
            Climate::Storm => Climate::Clear,
            _ => Climate::Rain,
        };
        let start = current.game_seconds.floor() as i64;
        let (to, ground_to) = self.climate.conditions();
        self.weather = Weather {
            start,
            end: start + 35,
            next: start + 220,
            from: Layers { cloud: current.weather.x, rain: current.weather.y, fog: current.weather.z, snow: current.weather.w },
            ground_from: GroundWeather { wetness: current.ground.x, snow_cover: current.ground.y },
            to,
            ground_to,
        };
        self.next_sky = 0.;
        self.revision += 1;
        self.bag.clear();
    }

    fn tick(&mut self, offset: i64) {
        let mut now = self.state.game_seconds().unwrap_or(self.weather.start as f64);
        if offset > 0 {
            now += offset as f64;
            self.weather.start += offset;
            self.weather.end += offset;
            self.weather.next += offset;
            self.revision += 1;
        }
        if now < self.next_sky {
            return;
        }
        while now >= self.weather.next as f64 {
            self.advance();
        }
        self.next_sky = (now + 30.).min(self.weather.next as f64);
        let ms = (now * 1000.) as i64;
        self.state
            .apply(Snapshot {
                map: 1,
                instance: 1,
                revision: self.revision,
                seed: self.seed,
                digest: "offline".into(),
                sampled_ms: ms,
                sent_ms: ms,
                fixed_scene: false,
                rate: RATE,
                game_seconds: now,
                sky: Some(sky(now)),
                next_sky: Some(sky(self.next_sky)),
                next_sky_seconds: self.next_sky,
                weather: Some(self.weather),
                next_weather: Vec::new(),
            })
            .expect("离线环境参数错误");
    }
}

// 镜头内时钟保持十倍速，转场只平移天气区间，不跳过降水、积雪和干燥过程。
#[derive(Default)]
struct TimeCuts {
    previous: usize,
    manual: bool,
}
impl TimeCuts {
    fn advance(&mut self, now: i64, t: f32, paused: bool, hours: i64) -> i64 {
        if hours != 0 {
            self.manual = true;
            return hours * 3600;
        }
        if paused || self.manual {
            return 0;
        }
        let cuts = [(0., 21, 30), (15., 7, 30), (32., 9, 10), (58., 11, 45), (86., 13, 30), (112., 15, 30), (140., 17, 10), (163., 17, 58)];
        let stage = cuts.partition_point(|row| row.0 <= t).saturating_sub(1);
        if stage == self.previous {
            return 0;
        }
        self.previous = stage;
        let (_, h, m) = cuts[stage];
        (h * 3600 + m * 60 - now).rem_euclid(86400)
    }
}

pub fn update(mut forecast: ResMut<Forecast>, keys: Res<ButtonInput<KeyCode>>, mut frame: ResMut<EnvironmentFrame>, tour: Res<crate::tour::Tour>) {
    let hours = if keys.just_pressed(KeyCode::KeyN) {
        12
    } else if keys.just_pressed(KeyCode::KeyT) {
        6
    } else {
        0
    };
    if keys.just_pressed(KeyCode::KeyR) {
        forecast.cycle_rain();
    }
    let now = forecast.state.game_seconds().map_or(forecast.weather.start, |t| t as i64);
    let offset = forecast.cuts.advance(now, tour.t, tour.paused, hours);
    forecast.tick(offset);
    frame.0 = forecast.state.sample();
}

pub fn zone(time: Res<Time>, tour: Res<crate::tour::Tour>, mut fog: ResMut<bevy_mmo_kit::area_fog::AreaFog>, mut baseline: ResMut<bevy_mmo_kit::environment::FogBaseline>) {
    let position = if tour.on_road { tour.position.xz() * vec2(1., -1.) } else { crate::route::HOME[tour.runner] };
    if let Some(value) = fog.tick(position / 900., time.delta_secs()) {
        baseline.0 = value;
    }
}

pub fn ground(
    tour: Res<crate::tour::Tour>,
    frame: Res<EnvironmentFrame>,
    mask: Res<SnowMask>,
    mut land: ResMut<Assets<TerrainMaterial>>,
    mut extra: ResMut<Assets<ExtendedTerrain>>,
    mut surfaces: ResMut<Assets<Surface>>,
    mut grass: ResMut<Assets<Grass>>,
    mut previous: Local<Vec3>,
) {
    let feet = if tour.on_road { tour.position } else { Vec3::splat(-1e6) };
    scene::player_shadow(&mut land, &Transform::from_translation(feet).with_rotation(Quat::from_rotation_y(tour.yaw)));
    let weather = frame.ground_material();
    if weather.xyz() == *previous {
        return;
    }
    scene::ground_weather(&mut land, &mut extra, weather, &mask.0);
    let snow = (weather.y * 128.).round();
    if snow != (previous.y * 128.).round() {
        scene::scenery_snow(&mut surfaces, &mut grass, snow / 128., &mask.0);
    }
    *previous = weather.xyz();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forecast_is_continuous_and_covers_all_conditions() {
        for seed in 0..32 {
            let mut f = Forecast::new(seed);
            for _ in 0..10 {
                let mut seen = Vec::new();
                for _ in 0..Climate::ALL.len() {
                    let (old, last) = (f.weather, f.climate);
                    f.advance();
                    assert!(f.weather.valid());
                    assert_ne!(f.climate, last);
                    assert!(!seen.contains(&f.climate));
                    assert_eq!(old.next, f.weather.start);
                    assert_eq!(old.to.value(), f.weather.from.value());
                    assert_eq!(old.ground_to.snow_cover, f.weather.ground_from.snow_cover);
                    assert_eq!(old.ground_to.wetness, f.weather.ground_from.wetness);
                    seen.push(f.climate);
                }
            }
        }
    }

    #[test]
    fn short_night_only_during_autoplay() {
        let mut cuts = TimeCuts::default();
        let mut now = 77400;
        assert_eq!(cuts.advance(now, 14.99, false, 0), 0);
        assert_eq!(cuts.advance(now, 15., true, 0), 0);
        for (t, h, m) in [(15., 7, 30), (32., 9, 10), (60., 11, 45), (90., 13, 30), (115., 15, 30), (142., 17, 10), (165., 17, 58), (0., 21, 30)] {
            now += cuts.advance(now, t, false, 0);
            assert_eq!(now % 86400, h * 3600 + m * 60);
            assert_eq!(cuts.advance(now, t + 1., false, 0), 0);
        }
        assert_eq!(cuts.advance(now, 1., false, 12), 43200);
        assert_eq!(cuts.advance(now, 56., false, 0), 0);
    }

    #[test]
    fn noon_midnight_and_skip() {
        assert!(sky(43200.).sun.y > 0.8 && sky(0.).sun.y < -0.8);
        let mut f = Forecast::new(42);
        f.tick(0);
        let before = f.state.sample().unwrap();
        f.tick(6 * 3600);
        let after = f.state.sample().unwrap();
        assert!((after.game_seconds - before.game_seconds - 21600.).abs() < 1.);
        assert_eq!(before.weather, after.weather);
        assert_eq!(RATE, 10.);
    }
}
