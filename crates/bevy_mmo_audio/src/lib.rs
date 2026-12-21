//! UnityWeb audio extraction, playback layers and scene music state machine.
//!
//! 本 crate 是将魂三国客户端引擎的可公开部分，独立于游戏玩法与美术资源。

pub mod audio;
pub mod audio_play;
pub mod audio_scene;

#[cfg(target_arch = "wasm32")]
mod worklet;
