//! UnityWeb audio extraction, playback layers and scene music state machine.
//!
//! 场景资源和玩法规则由接入方提供。

pub mod audio;
pub mod audio_play;
pub mod audio_scene;

#[cfg(target_arch = "wasm32")]
mod worklet;
