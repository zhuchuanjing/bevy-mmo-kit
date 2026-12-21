//! 把世界环境帧与运动相位混入场景声。音色由程序生成，用户音量由宿主提供。
use crate::world_environment::Frame;
use crate::audio_play::AudioSink;
#[cfg(not(target_arch = "wasm32"))]
use bevy::audio::AudioSinkPlayback;
use bevy::{
    audio::Volume,
    ecs::system::SystemParam,
    prelude::*,
};
use std::f32::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Sound {
    Wind,
    Rain,
    Snow,
    Birds,
    Insects,
    Thunder,
    Step(bool, bool),
}

const RATE: usize = 22050;
fn source(sound: Sound) -> AudioSource {
    use Sound::*;
    let duration = match sound {
        Wind => 9.,
        Rain => 6.,
        Snow => 8.,
        Birds => 13.,
        Insects => 7.,
        Thunder => 4.,
        Step(..) => 0.24,
    };
    let n = (duration * RATE as f32) as usize;
    let size = (n as u32 * 2).to_le_bytes();
    let mut bytes = Vec::with_capacity(44 + n * 2);
    bytes.extend(b"RIFF");
    bytes.extend((36 + 2 * n as u32).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    bytes.extend((RATE as u32).to_le_bytes());
    bytes.extend((2 * RATE as u32).to_le_bytes());
    bytes.extend(b"\x02\0\x10\0data");
    bytes.extend(size);
    let (mut lo, mut mid, mut bass, mut seed) = (0., 0., 0., 7221u32);
    for i in 0..n {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let white = seed as i32 as f32 / i32::MAX as f32;
        let t = i as f32 / RATE as f32;
        let phase = TAU * t / duration;
        lo += 0.066 * (white - lo);
        mid += 0.47 * (white - mid);
        bass += 0.018 * (lo - bass);
        let v = match sound {
            Wind => (lo - bass) * (0.46 + 0.17 * (phase * 2.).sin() + 0.1 * (phase * 5.).cos()),
            Rain => 0.32 * (mid - lo) + 0.15 * white + 0.4 * lo + if white > 0.996 { 0.36 } else { 0. },
            Snow => (0.64 * lo + 0.06 * mid + 0.52 * bass) * (0.65 + 0.28 * (phase * 3.).sin()) + 0.17 * (white - mid) * ((phase * 37.).sin().max(0.)).powi(12),
            Thunder => bass * 3.7 * ((0.8 + 0.26 * (t * 13.).cos()) * (-t * 1.08).exp() + 0.27 * (-(t - 1.26).abs() * 4.).exp()) + 0.56 * lo * (-t * 5.).exp(),
            Birds => {
                let mut call = 0.;
                for (start, f, len) in [(0.62, 2240., 0.14), (0.81, 2560., 0.19), (4.23, 3120., 0.09), (4.48, 2710., 0.24), (9.13, 1980., 0.31)] {
                    let x = t - start;
                    if x > 0. && x < len {
                        call += 0.26 * (TAU * x * (f + 650. * x / len - 860. * (x / len).powi(2))).sin() * (TAU * 0.5 * x / len).sin().powi(2);
                    }
                }
                call
            }
            Insects => 0.17 * (TAU * t * 4150.).sin() * (TAU * t * 28.).sin().max(0.) * (TAU * t * 1.43).sin().max(0.) * (0.65 + 0.3 * (phase * 3.).cos()),
            Step(hoof, snow) => {
                let hit = if hoof { 0.75 * (TAU * t * (184. - 230. * t)).sin() + 0.12 * white } else { 0.92 * lo + 0.26 * mid };
                let crunch = if snow { 0.68 * (white - mid) * (0.54 + 0.4 * (370. * t).cos()) } else { 0.14 * mid };
                hit * (-t * if hoof { 36. } else { 23. }).exp() * if snow { 0.54 } else { 1. } + crunch * (-t * 14.).exp()
            }
        };
        let edge = (t * 500.).min(1.) * ((duration - t) * 500.).min(1.);
        bytes.extend((((v * edge).clamp(-1., 1.) * 31000.).round() as i16).to_le_bytes());
    }
    AudioSource { bytes: bytes.into() }
}

#[derive(Component)]
struct Playing(Sound, f32);

#[derive(Default)]
struct State {
    bank: std::collections::HashMap<Sound, Handle<AudioSource>>,
    foot: Option<(bool, bool)>,
    thunder: f32,
}

/// `stride` 为一个完整步态周期的相位，站立和腾空时传 None。
#[derive(Default)]
pub struct Mix {
    pub effects: f32,
    pub stride: Option<f32>,
    pub mounted: bool,
}

#[derive(SystemParam)]
pub struct Outdoor<'w, 's> {
    commands: Commands<'w, 's>,
    sources: ResMut<'w, Assets<AudioSource>>,
    active: Query<'w, 's, (Entity, &'static Playing, &'static mut AudioSink)>,
    pending: Query<'w, 's, &'static Playing, Without<AudioSink>>,
    state: Local<'s, State>,
    time: Res<'w, Time>,
}

fn levels(frame: Option<Frame>) -> [f32; 5] {
    let Some(f) = frame else { return [0.; 5] };
    let rain = f.weather.y;
    let snow = f.weather.w;
    let calm = (1. - rain - snow).max(0.);
    [0.059 + rain * 0.083 + snow * 0.046, 0.27 * rain, 0.24 * snow, 0.13 * f.daylight() * calm, 0.108 * (1. - f.daylight()) * calm]
}

impl Outdoor<'_, '_> {
    fn start(&mut self, sound: Sound, gain: f32, repeat: bool, mix: &Mix) {
        if self.pending.iter().any(|s| s.0 == sound) {
            return;
        }
        let source = self.state.bank.entry(sound).or_insert_with(|| self.sources.add(source(sound))).clone();
        let initial = if repeat { 0. } else { gain * mix.effects };
        let settings = if repeat { PlaybackSettings::LOOP } else { PlaybackSettings::DESPAWN };
        self.commands.spawn((Name::new(format!("场景音效 {sound:?}")), Playing(sound, gain), AudioPlayer::new(source), settings.with_volume(Volume::Linear(initial))));
    }
    /// 每帧调用一次。停止提供环境帧时回收室外循环，保留房间内主动传入的脚步声。
    pub fn update(&mut self, frame: Option<Frame>, mix: Mix) {
        use Sound::*;
        let dt = self.time.delta_secs();
        let gains = levels(frame);
        let loops = [Wind, Rain, Snow, Birds, Insects];
        let target = |i: usize| gains[i] * mix.effects;
        let mut seen = [false; 5];
        for (id, Playing(sound, gain), mut sink) in &mut self.active {
            let Some(i) = loops.iter().position(|s| s == sound) else {
                sink.set_volume(Volume::Linear(mix.effects * gain));
                continue;
            };
            seen[i] = true;
            let want = target(i);
            let volume = sink.volume().to_linear();
            let next = volume + (want - volume) * (1. - (-dt * 5.).exp());
            if want == 0. && (next < 0.0002 || mix.effects == 0.) {
                sink.stop();
                self.commands.entity(id).despawn();
            } else if (volume - next).abs() > 0.000001 {
                sink.set_volume(Volume::Linear(next));
            }
        }
        for (i, sound) in loops.into_iter().enumerate() {
            if !seen[i] && target(i) > 0. {
                self.start(sound, 1., true, &mix);
            }
        }
        let storm = frame.is_some_and(|f| f.weather.y > 0.89);
        if !storm {
            self.state.thunder = 0.;
        } else {
            self.state.thunder -= dt;
            if self.state.thunder <= 0. && mix.effects > 0. {
                self.start(Thunder, 0.4, false, &mix);
                self.state.thunder = 11. + crate::audio_play::random() * 10.;
            }
        }
        let foot = mix.stride.map(|p| (mix.mounted, p.rem_euclid(1.) >= 0.5));
        if foot.is_some() && foot != self.state.foot && mix.effects > 0. {
            let snow = frame.is_some_and(|f| f.ground.y > 0.13 || f.weather.w > 0.28);
            self.start(Step(mix.mounted, snow), if mix.mounted { 0.105 } else { 0.29 }, false, &mix);
        }
        self.state.foot = foot;
    }
}

#[test]
fn outdoor_samples_decode_and_are_audible() {
    use Sound::*;
    use bevy::audio::Decodable;
    for sound in [Wind, Rain, Snow, Birds, Insects, Thunder, Step(false, false), Step(false, true), Step(true, false), Step(true, true)] {
        let wave = source(sound);
        let samples: Vec<_> = wave.decoder().collect();
        assert_eq!(samples.len() * 2 + 44, wave.bytes.len());
        assert!(samples.iter().any(|v| v.abs() > 0.05));
    }
    assert_eq!(levels(None), [0.; 5]);
}
