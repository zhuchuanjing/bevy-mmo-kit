use bevy::{
    audio::{AudioLoader, AudioSource, GlobalVolume, PlaybackMode, Volume},
    prelude::*,
};
use std::{sync::atomic::{AtomicBool, AtomicU32, Ordering}, time::Duration};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(js_namespace = bevy_mmo)]
extern "C" {
    fn audio_start(
        key: &str, bytes: &[u8], gain: f32, speed: f32, paused: bool,
        repeat: bool, start_time: f64, duration: f64,
    ) -> u32;
    fn audio_position(id: u32) -> f64;
    fn audio_ended(id: u32) -> bool;
    fn audio_control(id: u32, name: &str, value: f32);
}

/// 网页音源控制。采样、循环和合成在独立音频线程执行。
#[derive(Component)]
pub struct AudioSink {
    id: u32,
    volume: Volume,
    global: f32,
    speed: AtomicU32,
    paused: AtomicBool,
    muted: bool,
}

impl AudioSink {
    pub fn volume(&self) -> Volume { self.volume }
    pub fn position(&self) -> Duration { Duration::from_secs_f64(audio_position(self.id)) }
    pub fn speed(&self) -> f32 { f32::from_bits(self.speed.load(Ordering::Relaxed)) }
    pub fn is_paused(&self) -> bool { self.paused.load(Ordering::Relaxed) }

    pub fn set_volume(&mut self, volume: Volume) {
        self.volume = volume;
        if !self.muted {
            audio_control(self.id, "gain", volume.to_linear() * self.global);
        }
    }

    pub fn set_speed(&self, speed: f32) {
        if speed.is_finite() && speed > 0. {
            self.speed.store(speed.to_bits(), Ordering::Relaxed);
            audio_control(self.id, "speed", speed);
        }
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::Relaxed);
        audio_control(self.id, "pause", 1.);
    }

    pub fn play(&self) {
        self.paused.store(false, Ordering::Relaxed);
        audio_control(self.id, "pause", 0.);
    }

    pub fn stop(&self) { audio_control(self.id, "stop", 0.); }
}

impl Drop for AudioSink {
    fn drop(&mut self) { self.stop(); }
}

pub(crate) fn install(app: &mut App) {
    app.init_resource::<GlobalVolume>()
        .init_asset::<AudioSource>()
        .init_asset_loader::<AudioLoader>()
        .add_systems(PostUpdate, (start_queued, clean_up_finished).chain());
}

fn start_queued(
    mut commands: Commands,
    clips: Res<Assets<AudioSource>>,
    global_volume: Res<GlobalVolume>,
    queued: Query<(Entity, &AudioPlayer<AudioSource>, &PlaybackSettings), Without<AudioSink>>,
) {
    let global = global_volume.volume.to_linear();
    for (entity, player, settings) in &queued {
        let Some(clip) = clips.get(&player.0) else { continue };
        let gain = if settings.muted { 0. } else { settings.volume.to_linear() * global };
        let speed = if settings.speed.is_finite() && settings.speed > 0. { settings.speed } else { 1. };
        let id = audio_start(
            &format!("{:?}", player.0.id()), clip.as_ref(), gain, speed, settings.paused,
            matches!(settings.mode, PlaybackMode::Loop),
            settings.start_position.map_or(0., |t| t.as_secs_f64()),
            settings.duration.map_or(f64::INFINITY, |t| t.as_secs_f64()),
        );
        commands.entity(entity).insert(AudioSink {
            id,
            global,
            volume: settings.volume,
            speed: AtomicU32::new(speed.to_bits()),
            paused: AtomicBool::new(settings.paused),
            muted: settings.muted,
        });
    }
}

fn clean_up_finished(
    mut commands: Commands,
    playing: Query<(Entity, &AudioSink, &PlaybackSettings)>,
) {
    for (entity, sink, settings) in &playing {
        if !audio_ended(sink.id) { continue; }
        match settings.mode {
            PlaybackMode::Despawn => { commands.entity(entity).try_despawn(); }
            PlaybackMode::Remove => { commands.entity(entity).remove::<(AudioSink, AudioPlayer<AudioSource>, PlaybackSettings)>(); }
            _ => {}
        }
    }
}
