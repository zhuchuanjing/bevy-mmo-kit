//! Binary websocket frames, in-flight requests, browser entry bridge and HTTP requests.
//!
//! 场景资源和玩法规则由接入方提供。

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
