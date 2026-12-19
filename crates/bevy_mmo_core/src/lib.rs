//! ASTC / BC7 texture loading, mip generation, and keyframe curve sampling.
//!
//! 本 crate 是将魂三国客户端引擎的可公开部分，独立于游戏玩法与美术资源。

pub mod texture;
pub mod original_astc;
pub mod curve;
