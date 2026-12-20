//! 音乐播放沿用经典客户端的区域网格、原始曲目、淡入淡出与等待时间。
use crate::{cast::Stride, tour::Tour, village::Village};
use bevy::{audio::AudioSinkPlayback, prelude::*};
use bevy_mmo_kit::{
    ambience::{Mix, Outdoor},
    audio_play::{self, Track, Voice},
    audio_scene::{LiveVoices, SceneAudio, SceneMap, SceneVoices, World},
    environment::EnvironmentFrame,
};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Default, Resource)]
pub struct Settings {
    mute_music: bool,
    mute_effects: bool,
}

pub fn weather(mut sound: Outdoor, frame: Res<EnvironmentFrame>, tour: Res<Tour>, stride: Res<Stride>, keys: Res<ButtonInput<KeyCode>>, mut settings: ResMut<Settings>) {
    if keys.just_pressed(KeyCode::KeyM) {
        settings.mute_music = !settings.mute_music;
    }
    if keys.just_pressed(KeyCode::KeyV) {
        settings.mute_effects = !settings.mute_effects;
    }
    sound.update(frame.0, Mix { effects: if settings.mute_effects { 0. } else { 1. }, stride: stride.0, mounted: tour.riding });
}

#[derive(Deserialize)]
pub struct Library {
    map: SceneMap,
    durations: HashMap<String, f32>,
}
impl World for Library {
    fn elevation(&self, _: Vec2) -> f32 {
        unreachable!("区域音乐不查询空间发射器")
    }
    fn position(&self, _: i64) -> Option<Vec2> {
        None
    }
    fn visible(&self, _: i64) -> bool {
        false
    }
    fn duration(&self, file: &str) -> f32 {
        self.durations[file]
    }
}

pub fn music(
    mut commands: Commands,
    assets: Res<AssetServer>,
    village: Res<Village>,
    tour: Res<Tour>,
    mut live: LiveVoices,
    mut state: Local<SceneAudio>,
    mut lib: Local<Option<Library>>,
    time: Res<Time<Real>>,
    settings: Res<Settings>,
) {
    let now = time.elapsed_secs_f64();
    let library = lib.get_or_insert_with(|| serde_json::from_slice(&village.read("audio/music.json")).expect("卧龙村音乐表损坏"));
    let mut voices =
        SceneVoices { commands: &mut commands, assets: &assets, folder: "audio", channel_gain: |_| if settings.mute_music { 0. } else { 0.5 }, off: false, voices: &mut live };
    if state.map().is_none() {
        let grid = village.read("audio/1.bin");
        assert_eq!(grid.len(), 65536);
        state.enter(&mut voices, 1, Some(grid), 0, None, now);
    }
    let at = if tour.on_road { Vec2::new(tour.position.x, -tour.position.z) } else { crate::route::HOME[1] };
    state.music(&mut voices, library, 1, &library.map.areas, Vec2::from_array(library.map.size), at, None, now);
}

pub fn balance(time: Res<Time<Real>>, settings: Res<Settings>, mut voices: Query<(&Voice, Option<&Track>, &mut AudioSink)>) {
    audio_play::balance(&time, &mut voices, |_| if settings.mute_music { 0. } else { 0.5 });
}

pub fn trace(sinks: Query<(&Name, &AudioSink)>, mut logged: Local<std::collections::HashSet<String>>) {
    for (name, sink) in &sinks {
        if sink.position().as_millis() > 12 && sink.volume().to_linear() > 0.001 && !logged.contains(name.as_str()) {
            println!("播放 {name} 进度 {:.3} 秒，音量 {:.3}", sink.position().as_secs_f32(), sink.volume().to_linear());
            logged.insert(name.to_string());
        }
    }
}

#[test]
fn original_music_decodes() {
    use bevy::audio::Decodable;
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/audio");
    let library: Library = serde_json::from_slice(&std::fs::read(root.join("music.json")).unwrap()).unwrap();
    assert_eq!(library.durations.len(), 6);
    for (name, seconds) in library.durations {
        let audio = AudioSource { bytes: std::fs::read(root.join(&name)).unwrap().into() };
        assert!(seconds > 0. && audio.decoder().take(441000).any(|s| s.abs() > 0.001), "{name}");
    }
}
