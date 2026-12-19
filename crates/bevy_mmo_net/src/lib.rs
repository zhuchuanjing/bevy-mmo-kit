//! Binary websocket frames, in-flight requests, browser entry bridge and platform sign-in.
//!
//! 本 crate 是将魂三国客户端引擎的可公开部分，独立于游戏玩法与美术资源。

pub mod wire;
pub mod exchange;
#[cfg(target_arch = "wasm32")]
pub mod web_page;
#[cfg(not(target_arch = "wasm32"))]
pub mod native;
#[cfg(not(target_arch = "wasm32"))]
pub mod platform;
#[cfg(not(target_arch = "wasm32"))]
pub mod site;
pub mod roster;
