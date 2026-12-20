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
    Snow,
    Cloud,
}

impl Climate {
    pub fn label(self) -> &'static str {
        match self {
            Self::Clear => "Clear",
            Self::Mist => "Mist",
            Self::Rain => "Rain",
            Self::Snow => "Snow",
            Self::Cloud => "Overcast",
        }
    }

    fn conditions(self) -> (Layers, GroundWeather) {
        let [cloud, rain, fog, snow, wetness, snow_cover] = match self {
            Self::Clear => [0.12, 0., 0., 0., 0., 0.],
            Self::Mist => [0.48, 0., 0.86, 0., 0.36, 0.],
            Self::Rain => [0.96, 0.93, 0.48, 0., 1., 0.],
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
    seed: u64,
}

fn sky(seconds: f64) -> Sky {
    let angle = ((seconds.rem_euclid(DAY) / DAY - 0.25) * std::f64::consts::TAU) as f32;
    let latitude = 32_f32.to_radians();
    let pole = Vec3::new(0., latitude.sin(), -latitude.cos());
    let meridian = Quat::from_axis_angle(pole, angle) * Vec3::X;
    Sky { sun: -meridian, moon: meridian, meridian, pole, moon_phase: (0.5 + seconds / (29.53 * DAY)).fract() as f32 }
}

impl Forecast {
    pub fn new(seed: u64) -> Self {
        let mut state = State::default();
        state.enter(1, Some(1));
        let climate = Climate::Clear;
        let (from, ground_from) = climate.conditions();
        let start = 12 * 3600 + 20 * 60;
        Self {
            state,
            seed,
            climate,
            rng: fastrand::Rng::with_seed(seed),
            bag: Vec::new(),
            revision: 1,
            next_sky: 0.,
            weather: Weather { start, end: start + 60, next: start + 160, from, to: from, ground_from, ground_to: ground_from },
        }
    }

    fn advance(&mut self) {
        use Climate::*;
        if self.bag.is_empty() {
            self.bag.extend([Clear, Mist, Rain, Snow, Cloud]);
            self.rng.shuffle(&mut self.bag);
            if self.bag.last() == Some(&self.climate) {
                self.bag.swap(0, 4);
            }
        }
        self.climate = self.bag.pop().unwrap();
        let (to, ground_to) = self.climate.conditions();
        let start = self.weather.next;
        self.weather = Weather { start, end: start + 70, next: start + self.rng.i64(200..=300), from: self.weather.to, to, ground_from: self.weather.ground_to, ground_to };
    }

    fn tick(&mut self, skip: bool) {
        let mut now = self.state.game_seconds().unwrap_or(self.weather.start as f64);
        if skip {
            let offset = 6 * 3600;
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

pub fn update(mut forecast: ResMut<Forecast>, keys: Res<ButtonInput<KeyCode>>, mut frame: ResMut<EnvironmentFrame>) {
    forecast.tick(keys.just_pressed(KeyCode::KeyT));
    frame.0 = forecast.state.sample();
}

pub fn ground(
    frame: Res<EnvironmentFrame>,
    mask: Res<SnowMask>,
    mut land: ResMut<Assets<TerrainMaterial>>,
    mut extra: ResMut<Assets<ExtendedTerrain>>,
    mut surfaces: ResMut<Assets<Surface>>,
    mut grass: ResMut<Assets<Grass>>,
    mut previous: Local<Vec3>,
) {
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
                for _ in 0..5 {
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
    fn noon_midnight_and_skip() {
        assert!(sky(43200.).sun.y > 0.8 && sky(0.).sun.y < -0.8);
        let mut f = Forecast::new(42);
        f.tick(false);
        let before = f.state.sample().unwrap();
        f.tick(true);
        let after = f.state.sample().unwrap();
        assert!((after.game_seconds - before.game_seconds - 21600.).abs() < 1.);
        assert_eq!(before.weather, after.weather);
        assert_eq!(RATE, 10.);
    }
}
