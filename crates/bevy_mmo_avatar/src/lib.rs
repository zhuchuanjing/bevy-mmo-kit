//! Skeleton binding, pose blending, toon ramps, and in-window model previews.
//!
//! 本 crate 是将魂三国客户端引擎的可公开部分，独立于游戏玩法与美术资源。

pub mod skin;
mod tracks;
pub mod motion;
pub mod gait;
pub mod peer_motion;
pub mod pose;
pub mod toon;
pub mod role_preview;
pub mod role_sphere;
pub mod locomotion;
pub mod shaders;
pub mod assembly;
